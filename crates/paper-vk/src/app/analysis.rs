use super::photo;
use super::shared_support::FadeState;
use crate::vk;
use anyhow::{Result, ensure};
use cutout::Cut;
use paper_control::{AnalysisManifest, AnalysisTake, PreparedMaps, SourceCheck};
use paper_geom::View;
use paper_scene::tex::{MipLevel, PixelFormat, Pixels};
use reads::{Grain, Reads};
use std::path::{Path, PathBuf};

mod art;
mod contours;
mod cutout;
mod editorial;
mod grains;
mod reads;
mod regions;

const TEXTURE_POOL: u32 = 8;
const MISSING_ANALYSIS: &str = "transition effect needs analysis";
const MISSING_OUTGOING: &str = "transition effect needs outgoing analysis";
const MAP_SLOTS: usize = 3;
const MAP_SIZE: &str = "analysis map size";

type Plane = image::ImageBuffer<image::Luma<u16>, Vec<u16>>;
type Texture = Box<vk::SceneTexture>;
type Maps = [Option<Texture>; MAP_SLOTS];

pub(super) fn prepare(renderer: &mut vk::Renderer, fade: &mut FadeState, from: &str) -> Result<()> {
    let Some(take) = &fade.analysis else {
        let needed =
            fade.effect.and_then(paper_shaders::effect_take).is_some_and(|take| take.analysis);
        ensure!(!needed, MISSING_ANALYSIS);
        return Ok(());
    };
    let photos = [Path::new(from), Path::new(&fade.path)];
    fade.analysis_maps = Some(load(renderer, take, photos, fade.effect)?);
    Ok(())
}

pub(crate) fn load(
    renderer: &mut vk::Renderer,
    AnalysisTake { analysis, titles }: &AnalysisTake,
    photos: [&Path; 2],
    effect: Option<usize>,
) -> Result<[vk::AnalysisMaps; 2]> {
    let (outgoing, incoming) = analysis.load(photos[0], photos[1], SourceCheck::Content)?;
    let required =
        effect.and_then(paper_shaders::effect_take).is_none_or(|take| take.leaving.reads_media());
    ensure!(outgoing.is_some() || !required, MISSING_OUTGOING);
    let ([from_reads, to_reads], [from, to]) = (reads::reads(effect), analysis.sources(photos));
    let from_side = outgoing
        .map(|outgoing| Side::new(outgoing, from, photos[0], titles.from.as_deref()))
        .transpose()?;
    let to_side = Side::new(incoming, to, photos[1], titles.to.as_deref())?;
    let (from_planes, to_planes) = std::thread::scope(|scope| {
        let outgoing =
            from_side.as_ref().map(|side| scope.spawn(|| side.prepared.planes(from_reads)));
        let incoming = to_side.prepared.planes(to_reads);
        (joined(outgoing), incoming)
    });
    renderer.ensure_scene_pool(TEXTURE_POOL)?;
    let outgoing = match from_side.zip(from_planes?) {
        Some((side, planes)) => side.upload(renderer, from_reads, planes)?,
        None => unprepared(renderer, photos[0])?,
    };
    Ok([outgoing, to_side.upload(renderer, to_reads, to_planes?)?])
}

fn unprepared(renderer: &mut vk::Renderer, photo: &Path) -> Result<vk::AnalysisMaps> {
    let mut framing = vk::Framing::default();
    if let Some(page) = photo::view(photo) {
        framing.page = page.uv;
        framing.fill = page.fill_flag();
    }
    Ok(vk::AnalysisMaps {
        prepared: false,
        depth: Box::new(renderer.blank_map()?),
        subject: Box::new(renderer.blank_map()?),
        detail: Box::new(renderer.blank_map()?),
        atlas: None,
        art: vk::ArtUniforms::default(),
        framing,
        focus: Default::default(),
        subject_depth: Default::default(),
        coverage: Default::default(),
        light: Default::default(),
        grains: None,
    })
}

struct Side<'a> {
    manifest: AnalysisManifest,
    prepared: Prepared,
    source: &'a Path,
    title: Option<&'a str>,
    size: (u32, u32),
    view: Option<View>,
    area: Option<[u32; 4]>,
    framing: vk::Framing,
}

struct Prepared {
    maps: PreparedMaps,
    size: (u32, u32),
}

pub(super) struct Photo<'a> {
    pub(super) path: &'a Path,
    prepared: &'a Prepared,
}

struct Planes {
    depth: Option<Plane>,
    subject: Option<Plane>,
    lines: Option<image::GrayImage>,
}

impl Prepared {
    fn planes(&self, reads: Reads) -> Result<Planes> {
        let decodes = reads.decodes();
        std::thread::scope(|scope| {
            let depth = decodes.depth.then(|| scope.spawn(|| self.depth()));
            let lines = decodes.lines.then(|| scope.spawn(|| self.lines()));
            let subject = decodes.subject.then(|| self.subject()).transpose()?;
            Ok(Planes { depth: joined(depth)?, subject, lines: joined(lines)? })
        })
    }

    fn depth(&self) -> Result<Plane> {
        let (width, height) = self.size;
        let words = self.maps.depth()?.full([width, height]);
        Ok(Plane::from_raw(width, height, words).expect("depth plane size"))
    }

    fn subject(&self) -> Result<Plane> {
        let field = self.maps.field()?;
        ensure!(field.size == [self.size.0, self.size.1], MAP_SIZE);
        Ok(Plane::from_raw(field.size[0], field.size[1], field.data).expect("field plane size"))
    }

    fn lines(&self) -> Result<image::GrayImage> {
        let ink = self.maps.ink()?;
        ensure!(ink.size == [self.size.0, self.size.1], MAP_SIZE);
        Ok(image::GrayImage::from_raw(ink.size[0], ink.size[1], ink.data).expect("ink plane size"))
    }
}

impl Photo<'_> {
    pub(super) fn open(&self) -> Result<image::DynamicImage> {
        match image::open(self.path) {
            Ok(photo) => Ok(photo),
            Err(_) => Ok(image::DynamicImage::ImageLuma8(self.prepared.lines()?)),
        }
    }
}

impl<'a> Side<'a> {
    fn new(
        (manifest, maps): (AnalysisManifest, PathBuf),
        source: &'a Path,
        photo: &'a Path,
        title: Option<&'a str>,
    ) -> Result<Self> {
        let size = (manifest.width, manifest.height);
        let page = photo::view(photo);
        let view = page.map(|page| page.over(size));
        let area = view.map(|view| view.window(size, view.raster(size)));
        let mut framing = vk::Framing::default();
        if let (Some(page), Some(view), Some(area)) = (page, view, area) {
            framing.maps = view.uv;
            framing.page = page.uv;
            framing.window = View::crop(area, size).inverse().uv;
            framing.depth_window = framing.window;
            framing.fill = page.fill_flag();
        }
        let prepared = Prepared { maps: PreparedMaps::open(&maps)?, size };
        Ok(Self { manifest, prepared, source, title, size, view, area, framing })
    }

    fn photo(&self) -> Photo<'_> {
        Photo { path: self.source, prepared: &self.prepared }
    }

    fn lines_map(&self, renderer: &mut vk::Renderer, lines: image::GrayImage) -> Result<Texture> {
        line_texture(renderer, photo::cropped(self.area, lines))
    }

    fn field_map(&self, renderer: &mut vk::Renderer, plane: Plane) -> Result<Texture> {
        field(renderer, photo::cropped(self.area, plane))
    }

    fn outline_map(&self, renderer: &mut vk::Renderer, subject: Plane) -> Result<Texture> {
        upload(renderer, &field_pixels(photo::cropped(self.area, subject)))
    }

    fn silhouette(
        &self,
        renderer: &mut vk::Renderer,
        cut: Cut,
        subject: Option<Plane>,
        depth: Option<Plane>,
    ) -> Result<(vk::ArtUniforms, Texture, Maps)> {
        let subject = decoded(subject);
        let photo = (cut == Cut::Plate).then(|| self.photo().open()).transpose()?;
        let built = cutout::build(&subject, cut, photo.as_ref());
        let sheet = upload(renderer, &built.sheet)?;
        let maps = match cut {
            Cut::Hole => [Some(self.field_map(renderer, decoded(depth))?), None, None],
            Cut::Plate => [
                None,
                Some(self.field_map(renderer, subject)?),
                built.plate.map(|plate| upload(renderer, &plate)).transpose()?,
            ],
        };
        Ok((built.art, sheet, maps))
    }

    fn coarse_depth(&mut self, renderer: &mut vk::Renderer, mut plane: Plane) -> Result<Texture> {
        if let Some([_, _, width, height]) = self.area {
            while plane.len() > width as usize * height as usize {
                plane = halved(&plane);
            }
            self.framing.depth_window = View::default().uv;
        }
        field(renderer, plane)
    }

    fn upload(
        mut self,
        renderer: &mut vk::Renderer,
        reads: Reads,
        planes: Planes,
    ) -> Result<vk::AnalysisMaps> {
        let mut art = vk::ArtUniforms::default();
        let mut atlas = None;
        let mut grains = None;
        let Planes { depth, subject, lines } = planes;
        let [depth, subject, detail] = match reads {
            Reads::Nothing => [None, None, None],
            Reads::Swatches => {
                art = art::swatches(&self.photo().open()?);
                [None, None, None]
            }
            Reads::Subject => [None, Some(self.field_map(renderer, decoded(subject))?), None],
            Reads::Cutout => {
                let subject = decoded(subject);
                art = art::swatches(&self.photo().open()?);
                art.bounds = editorial::silhouette(&subject).bounds;
                [None, Some(self.field_map(renderer, subject)?), None]
            }
            Reads::Palette => {
                art = art::swatches(&self.photo().open()?);
                [
                    Some(self.field_map(renderer, decoded(depth))?),
                    Some(self.field_map(renderer, decoded(subject))?),
                    None,
                ]
            }
            Reads::Contours | Reads::Drawing => {
                let (subject, depth) = (decoded(subject), decoded(depth));
                let lines = (reads == Reads::Drawing).then(|| decoded(lines));
                let source = art::Source {
                    subject: &subject,
                    depth: &depth,
                    lines: lines.as_ref(),
                    photo: &self.photo(),
                    view: self.view,
                };
                let (pixels, uniforms, window) = art::build(&self.manifest, &source)?;
                art = uniforms;
                self.framing.art_window = window;
                let mut detail = upload(renderer, &pixels)?;
                if let Some(lines) = lines {
                    atlas = Some(detail);
                    detail = self.lines_map(renderer, lines)?;
                }
                [None, Some(self.outline_map(renderer, subject)?), Some(detail)]
            }
            Reads::Editorial(style) => {
                let subject = decoded(subject);
                let source = editorial::Source { photo: &self.photo(), title: self.title };
                let prepared = editorial::build(&subject, &source, style)?;
                art = prepared.art;
                atlas = Some(upload(renderer, &prepared.lettering)?);
                let depth = depth.map(|plane| self.coarse_depth(renderer, plane)).transpose()?;
                let detail = upload(renderer, &prepared.detail)?;
                [depth, Some(self.field_map(renderer, subject)?), Some(detail)]
            }
            Reads::Grains(grain) => {
                let depth = photo::cropped(self.area, decoded(depth));
                let subject =
                    (grain != Grain::Depth).then(|| photo::cropped(self.area, decoded(subject)));
                let title =
                    (grain == Grain::Title).then(|| editorial::title(self.title, self.source));
                let maps = [Some(&depth), subject.as_ref()]
                    .map(|plane| plane.map(|plane| field(renderer, plane.clone())).transpose());
                let [depth_map, subject_map] = maps;
                let photo = self.photo().open()?;
                let source =
                    grains::source(&photo, (subject, depth), self.framing, title.as_deref());
                grains = Some(std::sync::Arc::new(source));
                [depth_map?, subject_map?, None]
            }
            Reads::Silhouette(cut) => {
                let (cut_art, sheet, maps) = self.silhouette(renderer, cut, subject, depth)?;
                (art, atlas) = (cut_art, Some(sheet));
                maps
            }
            Reads::All => [
                Some(self.field_map(renderer, decoded(depth))?),
                Some(self.field_map(renderer, decoded(subject))?),
                Some(self.lines_map(renderer, decoded(lines))?),
            ],
        };
        let mut bound = |map: Option<Texture>| match map {
            Some(map) => anyhow::Ok(map),
            None => Ok(Box::new(renderer.blank_map()?)),
        };
        Ok(vk::AnalysisMaps {
            prepared: true,
            depth: bound(depth)?,
            subject: bound(subject)?,
            detail: bound(detail)?,
            atlas,
            art,
            framing: self.framing,
            focus: self.manifest.focus,
            subject_depth: self.manifest.subject_depth,
            coverage: self.manifest.coverage,
            light: self.manifest.light,
            grains,
        })
    }
}

fn joined<T>(job: Option<std::thread::ScopedJoinHandle<'_, Result<T>>>) -> Result<Option<T>> {
    job.map(|job| job.join().expect("analysis decode")).transpose()
}

fn decoded<T>(plane: Option<T>) -> T {
    plane.expect("decoded for the take")
}

fn field(renderer: &mut vk::Renderer, plane: Plane) -> Result<Texture> {
    let nearest = !renderer.filters_linearly(ash::vk::Format::R16_UNORM);
    texture(renderer, &field_pixels(plane), nearest)
}

fn halved(plane: &Plane) -> Plane {
    let (width, height) = ((plane.width() / 2).max(1), (plane.height() / 2).max(1));
    Plane::from_fn(width, height, |x, y| {
        let [u, v] = [(x, width), (y, height)].map(|(at, side)| (at as f32 + 0.5) / side as f32);
        image::imageops::sample_bilinear(plane, u, v).expect("inside the plane")
    })
}

fn field_pixels(plane: Plane) -> Pixels {
    let (width, height) = plane.dimensions();
    let data = plane.into_raw().into_iter().flat_map(u16::to_le_bytes).collect();
    Pixels { format: PixelFormat::R16, levels: vec![MipLevel { width, height, data }] }
}

fn upload(renderer: &mut vk::Renderer, pixels: &Pixels) -> Result<Texture> {
    let nearest = !renderer.filters_linearly(vk::Renderer::texture_format(pixels.format));
    Ok(Box::new(renderer.create_scene_texture_pixels(
        pixels,
        true,
        nearest,
        vk::MipSampling::Disabled,
    )?))
}

fn line_texture(renderer: &mut vk::Renderer, lines: image::GrayImage) -> Result<Texture> {
    let (width, height) = lines.dimensions();
    let level = MipLevel { width, height, data: lines.into_raw() };
    texture(renderer, &Pixels { format: PixelFormat::R8, levels: vec![level] }, false)
}

fn texture(renderer: &mut vk::Renderer, pixels: &Pixels, nearest: bool) -> Result<Texture> {
    let sampling = if nearest { vk::MipSampling::Disabled } else { vk::MipSampling::Linear };
    Ok(Box::new(renderer.create_scene_texture_pixels(pixels, true, nearest, sampling)?))
}

#[cfg(test)]
#[path = "analysis_tests.rs"]
pub(crate) mod tests;
