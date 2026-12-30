use anyhow::{Context, Result};
use paper_control::{Face, Widget, WidgetScene};
use paper_runtime::minute::MinuteTimer;
use paper_widgets::{Lettering, Moment, Outline, Place, Scene, Tones};

mod snapshot;

use snapshot::{Snapshot, Snapshots};

use super::StreamTarget;

const OPAQUE_TINT: [f32; 4] = [1.0; 4];
const LOOK_SWAP_PROGRESS: f32 = 0.5;
use crate::vk::{Renderer, SceneBlend, SceneQuad};

#[derive(Default)]
pub(crate) struct Widgets {
    scene: Option<WidgetScene>,
    snapshots: Option<Snapshots>,
    lettering: Option<Lettering>,
    timer: Option<MinuteTimer>,
    looks: Vec<Option<Look>>,
    restyled: bool,
    pub(crate) pending: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Look {
    tones: Tones,
    cut: Option<Vec<u8>>,
}

#[derive(Clone, Copy)]
pub(super) struct Layer<'a> {
    face: Face,
    place: Place,
    tones: Tones,
    cut: Option<&'a [u8]>,
}

pub(crate) struct LookSwap {
    incoming: Option<Vec<Option<Look>>>,
}

impl LookSwap {
    pub(crate) fn start(
        widgets: &mut Widgets,
        [outgoing, incoming]: [Vec<Option<Look>>; 2],
    ) -> Self {
        widgets.set_looks(outgoing);
        Self { incoming: Some(incoming) }
    }

    pub(crate) fn update(&mut self, widgets: &mut Widgets, progress: f32) {
        if let Some(looks) = self.incoming.take_if(|_| progress >= LOOK_SWAP_PROGRESS) {
            widgets.set_looks(looks);
        }
    }
}

pub(crate) fn looks(
    scene: &WidgetScene,
    target: &StreamTarget,
    picture: Option<&str>,
) -> Result<Vec<Option<Look>>> {
    let Some(path) = picture else { return Ok(Vec::new()) };
    let (width, height, pixels) = super::load(path)?;
    let picture = paper_geom::Raster { width, height, pixels: &pixels };
    let buffer = [target.width, target.height];
    let mode = crate::fill::fill_mode();
    let outline = Outline::of(scene, std::path::Path::new(path));
    let shown = paper_widgets::Frame { image: [width, height], buffer, mode };
    let look = |widget: &Widget, place: Place| {
        let wanted = [place.origin[0], place.origin[1], place.size[0] as u32, place.size[1] as u32];
        let background = paper_control::worker_background();
        let (frame, ground) = paper_geom::compose_area(picture, buffer, mode, background, wanted);
        let [_, _, columns, rows] = frame;
        (columns > 0 && rows > 0).then(|| Look {
            tones: Tones::under(&scene.palette, &ground, frame, &place),
            cut: outline.as_ref().and_then(|outline| outline.behind(widget, shown, &place)),
        })
    };
    Ok(scene
        .widgets
        .iter()
        .map(|widget| placed(widget, target).and_then(|place| look(widget, place)))
        .collect())
}

fn layers<'a>(
    scene: &WidgetScene,
    looks: &'a [Option<Look>],
    target: &StreamTarget,
    tones: Tones,
) -> Vec<Layer<'a>> {
    scene
        .widgets
        .iter()
        .enumerate()
        .filter_map(|(index, widget)| {
            let look = looks.get(index).and_then(Option::as_ref);
            placed(widget, target).map(|place| Layer {
                face: widget.face,
                place,
                tones: look.map_or(tones, |look| look.tones),
                cut: look.and_then(|look| look.cut.as_deref()),
            })
        })
        .collect()
}

fn placed(widget: &paper_control::Widget, target: &StreamTarget) -> Option<Place> {
    if !widget.shown_on(&target.connector) {
        return None;
    }
    paper_widgets::place(
        target.logical,
        [target.width, target.height],
        paper_widgets::frame(widget.face),
        widget.pin,
        widget.height,
    )
}

impl Widgets {
    pub(crate) fn stream(socket: std::os::fd::RawFd) -> Self {
        let capable =
            snapshot::enabled(socket, std::env::var(snapshot::CAPABILITY).ok().as_deref());
        Self { snapshots: capable.then(Snapshots::default), ..Self::default() }
    }

    pub(crate) fn publish(&mut self, target: &StreamTarget, slot: usize) -> Result<()> {
        if let Some(snapshots) = &mut self.snapshots {
            snapshots.publish(target, slot)?;
        }
        Ok(())
    }

    fn set_looks(&mut self, looks: Vec<Option<Look>>) {
        if self.looks != looks {
            self.looks = looks;
            self.restyled = true;
        }
    }

    pub(crate) fn wake_fd(&self) -> Option<i32> {
        self.timer.as_ref().map(MinuteTimer::raw)
    }

    pub(crate) fn sync(
        &mut self,
        incoming: Option<&WidgetScene>,
        target: &StreamTarget,
        renderer: &mut Renderer,
    ) -> Result<()> {
        let changed = incoming.is_some_and(|scene| self.scene.as_ref() != Some(scene));
        let tick = self.timer.as_ref().map(MinuteTimer::fire).transpose()?.unwrap_or(false);
        let restyled = std::mem::take(&mut self.restyled);
        if !changed && !tick && !restyled {
            return Ok(());
        }
        if let Some(scene) = incoming.filter(|_| changed) {
            scene.validate().context("stream widget scene")?;
            let visible = scene.widgets.iter().any(|widget| widget.shown_on(&target.connector));
            self.lettering = if visible {
                let font = scene.font.as_ref().map_or_else(
                    || Ok(paper_widgets::FONT.to_vec()),
                    |path| paper_widgets::read_font(path),
                )?;
                Some(Lettering::open(font).context("stream widget font")?)
            } else {
                None
            };
            self.timer = visible.then(MinuteTimer::new).transpose()?;
            self.scene = Some(scene.clone());
        }
        if tick {
            paper_runtime::clock::reload_zone();
        }
        let mut textures = Vec::new();
        let mut quads = Vec::new();
        if let (Some(scene), Some(lettering)) = (&self.scene, &self.lettering) {
            let time = paper_runtime::clock::local_now().context("stream widget clock")?;
            let paint = Scene {
                lettering,
                tones: Tones::over(&scene.palette, paper_widgets::luminance(scene.palette.shade)),
                moment: Moment::civil(time.hour, time.minute, time.weekday, time.day, time.month),
                labels: &scene.labels,
            };
            let layers = layers(scene, &self.looks, target, paint.tones);
            if let Some(snapshots) = self.snapshots.as_mut().filter(|snapshots| !snapshots.fallback)
            {
                match Snapshot::paint(&paint, &layers, [target.width, target.height]) {
                    Ok(snapshot) => {
                        snapshots.replace(snapshot);
                        lettering.sweep();
                        self.pending = true;
                        return Ok(());
                    }
                    Err(error) => {
                        tracing::warn!(%error, "stream widgets: gpu fallback");
                        snapshots.fallback = true;
                    }
                }
            }
            for Layer { face, place, tones, cut } in layers {
                let canvas = Scene { tones, ..paint }.paint(face, place, cut);
                let mut texture = renderer.create_scene_texture(
                    canvas.width as u32,
                    canvas.height as u32,
                    canvas.pixels.as_flattened(),
                )?;
                texture.premultiplied = true;
                quads.push(SceneQuad {
                    rect: [
                        place.origin[0] as f32 + canvas.width as f32 / 2.0,
                        place.origin[1] as f32 + canvas.height as f32 / 2.0,
                        canvas.width as f32,
                        canvas.height as f32,
                    ],
                    uv: [0.0, 0.0, 1.0, 1.0],
                    uv_axes: None,
                    uv_padding: false,
                    tint: OPAQUE_TINT,
                    angle: 0.0,
                    projection: None,
                    order_bias: 0,
                    texture: textures.len(),
                    blend: SceneBlend::Alpha,
                });
                textures.push(texture);
            }
            lettering.sweep();
        }
        if let Some(snapshots) = &mut self.snapshots {
            snapshots.replace(None);
            if !snapshots.fallback {
                self.pending = true;
                return Ok(());
            }
        }
        renderer.set_overlay(textures, quads)?;
        self.pending = true;
        Ok(())
    }
}

#[cfg(test)]
#[path = "widgets_tests.rs"]
pub(super) mod tests;
