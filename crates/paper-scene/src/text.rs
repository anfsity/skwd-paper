use crate::effects::Assets;
use crate::model::{Properties, Texture};
use crate::pkg::Package;
use serde_json::Value;

pub use paper_text::right_to_left;

pub mod batch;
mod decor;
mod font;
pub mod script;
pub(crate) mod system_font;

#[cfg(any(test, feature = "test-support"))]
pub use system_font::fixture_fonts;

const EM_PER_POINT_RATIO: f64 = 300.0 / 72.0;
pub const EM_PER_POINT: f32 = EM_PER_POINT_RATIO as f32;

fn em_from_points(pointsize: f32) -> f32 {
    (f64::from(pointsize) * EM_PER_POINT_RATIO) as f32
}

pub const FALLBACK_FONT: &str = "fonts/NotoSans-Regular.ttf";
const TEXT_INPUT_KIND: &str = "textinput";
const PROPERTIES_PATH: &str = "/general/properties";
const OBJECTS_FIELD: &str = "objects";
const TEXT_FIELD: &str = "text";
const USER_FIELD: &str = "user";
const TYPE_FIELD: &str = "type";
const VALUE_FIELD: &str = "value";
const LIMIT_WIDTH_FIELD: &str = "limitwidth";
const MAX_WIDTH_FIELD: &str = "maxwidth";
const LIMIT_ROWS_FIELD: &str = "limitrows";
const MAX_ROWS_FIELD: &str = "maxrows";
const LINE_BREAK: &str = "\n";
const RASTER_GUARD: f32 = 1.0;
pub const MAX_TEXT_EDGE: u32 = paper_text::MAX_EDGE;
const MAX_RASTER_BYTES: usize = 16 * 1024 * 1024;
const POINT_SIZE_FIELD: &str = "pointsize";
const DEFAULT_POINT_SIZE: f32 = 30.0;
const MAX_POINT_SIZE: f32 = 1024.0;
const FIT_MARGIN: f32 = 0.95;
const MAX_TEXT_CHARS: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HAlign {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VAlign {
    Top,
    Center,
    Bottom,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub width: f32,
    pub ascent: f32,
    pub descent: f32,
    pub line_height: f32,
    pub lines: usize,
}

impl Metrics {
    #[must_use]
    pub fn height(&self) -> f32 {
        self.ascent + self.descent + self.line_height * (self.lines.max(1) - 1) as f32
    }
}

#[must_use]
pub fn box_offset(metrics: &Metrics, halign: HAlign, valign: VAlign) -> (f32, f32) {
    let x = match halign {
        HAlign::Left => 0.0,
        HAlign::Center => -metrics.width * 0.5,
        HAlign::Right => -metrics.width,
    };
    let y = match valign {
        VAlign::Top => 0.0,
        VAlign::Center => {
            -metrics.ascent.ceil() * 0.5
                - metrics.line_height * (metrics.lines.max(1) - 1) as f32 * 0.5
        }
        VAlign::Bottom => -metrics.height(),
    };
    (x, y)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Bounds {
    pub size: [f32; 2],
    pub offset: [f32; 2],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Composite {
    pub size: [u32; 2],
    pub inset: [f32; 2],
}

impl Composite {
    fn of(metrics: &Metrics, inset: [f32; 2]) -> Self {
        let lines = metrics.lines.max(1) as f32;
        let size = [metrics.width, metrics.line_height * lines]
            .map(|edge| (edge.round() as u32).clamp(1, MAX_TEXT_EDGE));
        Self { size, inset }
    }
}

struct Block {
    boxes: Vec<(f32, f32)>,
    pen: f32,
    width: f32,
}

#[derive(Clone, Copy)]
struct Placement {
    halign: HAlign,
    valign: VAlign,
    raster: Raster,
}

struct Fit {
    face: Option<Face>,
    raster: Raster,
    extent: Option<[f32; 2]>,
}

struct Canvas {
    size: [u32; 2],
    box_width: f32,
    origin: [f32; 2],
    ring: Option<f32>,
}

struct Drawn {
    data: Vec<u8>,
    batch: batch::Batch,
    ring: Option<Vec<u8>>,
}

pub struct Rendered {
    pub bounds: Bounds,
    pub composite: Composite,
    pub texture: Texture,
    pub metrics: Metrics,
    pub offset: (f32, f32),
    pub live: Option<Prepared>,
    pub extent: Option<[f32; 2]>,
}

impl Rendered {
    #[must_use]
    pub fn layout(&self) -> ([f32; 2], [f32; 2]) {
        let size = self.extent.unwrap_or([self.texture.width as f32, self.texture.height as f32]);
        let offset = [
            self.offset.0 + size[0] * 0.5 - RASTER_GUARD,
            self.offset.1 + size[1] * 0.5 - RASTER_GUARD,
        ];
        (size, offset)
    }
}

fn direct_extent(metrics: &Metrics, guard: f32) -> [f32; 2] {
    [metrics.width.ceil() + 2.0 * guard, metrics.height().ceil() + 2.0 * guard]
}

#[must_use]
pub fn decorated(object: &Value, props: &Properties) -> bool {
    decor::Decor::of(object, props, em_of(object, props)).is_some()
}

fn em_of(object: &Value, props: &Properties) -> f32 {
    let pointsize = crate::model::number(object.get(POINT_SIZE_FIELD), props, DEFAULT_POINT_SIZE)
        .clamp(1.0, MAX_POINT_SIZE);
    em_from_points(pointsize)
}

fn raster_fits([width, height]: [f32; 2]) -> bool {
    width.max(height) <= MAX_TEXT_EDGE as f32
        && crate::tex::PixelFormat::Rgba8
            .level_bytes(width as u32, height as u32)
            .is_some_and(|bytes| bytes <= MAX_RASTER_BYTES)
}

fn fit_scale(extent: [f32; 2]) -> f32 {
    if raster_fits(extent) {
        return 1.0;
    }
    let [width, height] = extent;
    let pixels = MAX_RASTER_BYTES as f32 / crate::tex::RGBA8_PIXEL_BYTES as f32;
    let area = (pixels / (width * height)).sqrt();
    let edge = MAX_TEXT_EDGE as f32 / width.max(height);
    area.min(edge) * FIT_MARGIN
}

pub struct Prepared {
    face: std::cell::RefCell<Face>,
    assets: Assets,
    halign: HAlign,
    width: u32,
    height: u32,
    placeholder: String,
    raster: Raster,
    weekday: Option<Vec<String>>,
    clock: Option<crate::dynamic_text::clock::Clock>,
    date: Option<crate::dynamic_text::date::Date>,
}

impl Prepared {
    #[must_use]
    pub fn value(&self, now: crate::dynamic_text::LocalTime) -> String {
        if let Some(clock) = &self.clock {
            return clock.value(now);
        }
        if let Some(date) = &self.date {
            return date.value(now);
        }
        crate::dynamic_text::substitute_with(&self.placeholder, now, self.weekday.as_deref())
            .unwrap_or_else(|| self.placeholder.clone())
    }

    #[must_use]
    pub fn cadence(&self) -> crate::dynamic_text::Cadence {
        self.clock.as_ref().map_or_else(
            || crate::dynamic_text::cadence(&self.placeholder),
            crate::dynamic_text::clock::Clock::cadence,
        )
    }

    #[must_use]
    pub fn rasterize(&self, text: &str) -> Option<Texture> {
        let mut face = self.face.borrow_mut();
        face.load_fallbacks(&self.assets, text);
        face.rasterize_in(text, self.halign, self.width, self.height, self.raster)
    }
}

const LIVE_HEADROOM: f32 = 1.35;

fn dynamic_placeholder(object: &Value) -> Option<String> {
    let Value::Object(map) = object.get("text")? else {
        return None;
    };
    map.get("script")?;
    let placeholder = text_value(map.get("value"))?;
    let now = crate::dynamic_text::local_now()?;
    crate::dynamic_text::clock::Clock::from_text(object.get("text")?)
        .map(|clock| clock.value(now))
        .or_else(|| {
            crate::dynamic_text::date::Date::from_text(object.get("text")?)
                .map(|date| date.value(now))
        })
        .or_else(|| crate::dynamic_text::substitute(&placeholder, now))
        .map(|_| placeholder)
}

fn halign_of(value: Option<&Value>) -> HAlign {
    match value.and_then(Value::as_str).map(str::to_ascii_lowercase).as_deref() {
        Some("left") => HAlign::Left,
        Some("right") => HAlign::Right,
        _ => HAlign::Center,
    }
}

fn valign_of(value: Option<&Value>) -> VAlign {
    match value.and_then(Value::as_str).map(str::to_ascii_lowercase).as_deref() {
        Some("top") => VAlign::Top,
        Some("bottom") => VAlign::Bottom,
        _ => VAlign::Center,
    }
}

#[must_use]
pub fn text_value(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Object(map) => text_value(map.get("value")),
        _ => None,
    }
}

pub(crate) fn text_input<'a>(
    declarations: &'a serde_json::Map<String, Value>,
    name: &str,
) -> Option<(&'a str, &'a str)> {
    let (key, entry) = declarations.iter().find(|(key, _)| key.eq_ignore_ascii_case(name))?;
    if entry.get(TYPE_FIELD).and_then(Value::as_str) != Some(TEXT_INPUT_KIND) {
        return None;
    }
    Some((key, entry.get(VALUE_FIELD)?.as_str()?))
}

pub(crate) fn bind_user_values(
    scene: &mut Value,
    project: &Value,
    props: &crate::model::Properties,
) {
    let Some(declarations) = project.pointer(PROPERTIES_PATH).and_then(Value::as_object) else {
        return;
    };
    let Some(objects) = scene.get_mut(OBJECTS_FIELD).and_then(Value::as_array_mut) else {
        return;
    };
    for object in objects {
        let Some(text) = object.get_mut(TEXT_FIELD).and_then(Value::as_object_mut) else {
            continue;
        };
        let Some(name) = text.get(USER_FIELD).and_then(Value::as_str) else {
            continue;
        };
        if let Some((declared, authored)) = text_input(declarations, name) {
            let value = match props.get(&declared.to_ascii_lowercase()) {
                Some(crate::model::Property::Text(typed)) => typed.as_str(),
                _ => authored,
            };
            text.insert(
                VALUE_FIELD.into(),
                Value::String(value.chars().take(MAX_TEXT_CHARS).collect()),
            );
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
struct TextLimits {
    width: Option<f32>,
    rows: Option<usize>,
}

impl TextLimits {
    fn of(object: &Value, props: &Properties) -> Self {
        let width = object
            .get(LIMIT_WIDTH_FIELD)
            .and_then(Value::as_bool)
            .filter(|enabled| *enabled)
            .map(|_| crate::model::number(object.get(MAX_WIDTH_FIELD), props, MAX_TEXT_EDGE as f32))
            .filter(|width| width.is_finite() && *width > 0.0)
            .map(|width| width.min(MAX_TEXT_EDGE as f32));
        let rows = object
            .get(LIMIT_ROWS_FIELD)
            .and_then(Value::as_bool)
            .filter(|enabled| *enabled)
            .map(|_| crate::model::number(object.get(MAX_ROWS_FIELD), props, MAX_TEXT_CHARS as f32))
            .filter(|rows| rows.is_finite() && *rows > 0.0)
            .map(|rows| rows.min(MAX_TEXT_CHARS as f32) as usize);
        Self { width, rows }
    }

    fn apply(self, face: &Face, text: &str) -> Option<String> {
        wrap_text(text, self.width, self.rows, |line| {
            face.line_box(line).map(|(left, right)| right - left)
        })
    }
}

fn wrap_text(
    text: &str,
    width: Option<f32>,
    rows: Option<usize>,
    measure: impl Fn(&str) -> Option<f32>,
) -> Option<String> {
    if rows == Some(0) {
        return Some(String::new());
    }
    let mut lines = Vec::new();
    for source in text.split('\n') {
        let Some(width) = width else {
            if push_line(&mut lines, source.to_owned(), rows) {
                return Some(lines.join(LINE_BREAK));
            }
            continue;
        };
        let mut line = String::new();
        for word in source.split_inclusive(' ') {
            let before = line.len();
            line.push_str(word);
            if before > 0 && measure(line.trim_end())? > width {
                let remainder = line.split_off(before);
                if push_line(&mut lines, line.trim_end().to_owned(), rows) {
                    return Some(lines.join(LINE_BREAK));
                }
                remainder.trim_start().clone_into(&mut line);
            }
            while measure(line.trim_end())? > width {
                let mut split = None;
                for (index, ch) in line.char_indices() {
                    let end = index + ch.len_utf8();
                    if measure(line[..end].trim_end())? > width {
                        break;
                    }
                    split = Some(end);
                }
                let split = split.unwrap_or_else(|| line.chars().next().map_or(0, char::len_utf8));
                if split == line.len() {
                    break;
                }
                if push_line(&mut lines, line[..split].trim_end().to_owned(), rows) {
                    return Some(lines.join(LINE_BREAK));
                }
                line = line[split..].trim_start().to_owned();
            }
        }
        if push_line(&mut lines, line.trim_end().to_owned(), rows) {
            return Some(lines.join(LINE_BREAK));
        }
    }
    Some(lines.join(LINE_BREAK))
}

fn push_line(lines: &mut Vec<String>, line: String, rows: Option<usize>) -> bool {
    lines.push(line);
    rows.is_some_and(|rows| lines.len() >= rows)
}

fn font_bytes(pkg: &Package, assets: &Assets, name: &str) -> Option<std::sync::Arc<[u8]>> {
    if let Some(family) = name.strip_prefix("systemfont_") {
        return assets.fonts().resolve(assets, family);
    }
    let named = (!name.is_empty()).then_some(name);
    if let Some(bytes) = named.and_then(|name| pkg.find(name)) {
        return Some(assets.fonts().share(bytes));
    }
    let bytes = named
        .and_then(|name| assets.read_bytes(name))
        .or_else(|| assets.read_bytes(FALLBACK_FONT))?;
    Some(assets.fonts().share(&bytes))
}

pub struct Face {
    font: paper_text::Font,
    fallbacks: Vec<paper_text::Font>,
    fallback_loaded: bool,
}

impl Face {
    pub fn parse(bytes: impl Into<std::sync::Arc<[u8]>>, em: f32) -> Option<Self> {
        Some(Self {
            font: paper_text::Font::parse(bytes, em)?,
            fallbacks: Vec::new(),
            fallback_loaded: false,
        })
    }

    fn line_box(&self, line: &str) -> Option<(f32, f32)> {
        let mut cursor = 0.0f32;
        let mut ink_min = 0.0f32;
        let mut ink_max = 0.0f32;
        let mut failed = false;
        self.shape(line, |font, shaped| {
            let Some(glyph) = font.metrics(shaped.id) else {
                failed = true;
                return;
            };
            if glyph.width > 0 {
                let left = cursor + shaped.x + glyph.xmin as f32;
                ink_min = ink_min.min(left);
                ink_max = ink_max.max(left + glyph.width as f32);
            } else {
                ink_max = ink_max.max(cursor + shaped.advance);
            }
            cursor += shaped.advance;
        });
        (!failed).then_some((ink_min, ink_max))
    }

    #[must_use]
    pub fn middle_baseline(&self) -> f32 {
        self.font.middle_baseline()
    }

    #[must_use]
    pub fn pen(&self, line: &str) -> Option<[f32; 2]> {
        let (left, _) = self.line_box(line)?;
        Some([left, self.advance(line)])
    }

    #[must_use]
    pub fn advance(&self, line: &str) -> f32 {
        let mut advance = 0.0;
        self.shape(line, |_, shaped| advance += shaped.advance);
        advance
    }

    fn block(&self, text: &str) -> Option<Block> {
        let boxes = text.split('\n').map(|line| self.line_box(line)).collect::<Option<Vec<_>>>()?;
        let pen = boxes.iter().fold(0.0f32, |pen, (left, _)| pen.max(-left));
        let width = boxes.iter().fold(0.0f32, |width, (_, right)| width.max(*right)) + pen;
        Some(Block { boxes, pen, width })
    }

    #[must_use]
    pub fn measure(&self, text: &str) -> Option<Metrics> {
        let line = self.font.line_metrics();
        let block = self.block(text)?;
        Some(Metrics {
            width: block.width,
            ascent: line.ascent.ceil().max(0.0),
            descent: (-line.descent).max(0.0),
            line_height: line.height.max(1.0),
            lines: block.boxes.len(),
        })
    }

    #[must_use]
    fn draw(
        &self,
        text: &str,
        halign: HAlign,
        metrics: &Metrics,
        canvas: &Canvas,
    ) -> Option<Drawn> {
        let Canvas { size: [width, height], box_width, origin, ring } = *canvas;
        let mut glyphs = Vec::new();
        let mut data = vec![0u8; width as usize * height as usize * 4];
        let mut ring_plane = ring.map(|_| vec![0u8; width as usize * height as usize]);
        let mut stroked = true;
        let block = self.block(text)?;
        let clip =
            [((origin[0] + box_width).round() as i64).min(i64::from(width)), i64::from(height)];
        let widest =
            block.boxes.iter().fold(0.0f32, |widest, (left, right)| widest.max(right - left));
        let span = box_width - block.width + widest;
        for ((index, line), (left, right)) in text.split('\n').enumerate().zip(block.boxes) {
            let slack = span - (right - left);
            let mut cursor = origin[0]
                + block.pen
                + match halign {
                    HAlign::Left => 0.0,
                    HAlign::Center => (slack * 0.5).floor(),
                    HAlign::Right => slack,
                };
            let baseline = origin[1] + metrics.ascent + metrics.line_height * index as f32;
            let mut failed = false;
            self.shape(line, |font, shaped| {
                let Some((glyph, bitmap)) = font.rasterize(shaped.id) else {
                    failed = true;
                    return;
                };
                let [x0, y0] = paper_text::place(cursor, baseline, &shaped, glyph);
                if let (Some(radius), Some(plane)) = (ring, ring_plane.as_mut()) {
                    match font.rasterize_ring(shaped.id, radius) {
                        Some((outer, bitmap)) => {
                            let [left, top] = paper_text::place(cursor, baseline, &shaped, outer);
                            let bounds = [left, top, outer.width as i64, outer.height as i64];
                            if let Some(outer) = (batch::Glyph { bounds, bitmap })
                                .crop([i64::from(width), i64::from(height)])
                            {
                                outer.stamp(plane, width);
                            }
                        }
                        None => stroked = false,
                    }
                }
                cursor += shaped.advance;
                let bounds = [x0, y0, glyph.width as i64, glyph.height as i64];
                let Some(glyph) = (batch::Glyph { bounds, bitmap }).crop(clip) else {
                    return;
                };
                let [x0, y0, glyph_width, glyph_height] = glyph.bounds;
                for row in 0..glyph_height {
                    for col in 0..glyph_width {
                        let coverage = glyph.bitmap[(row * glyph_width + col) as usize];
                        let at = (((y0 + row) * i64::from(width) + x0 + col) * 4) as usize;
                        data[at] = 255;
                        data[at + 1] = 255;
                        data[at + 2] = 255;
                        let maximum = u16::from(u8::MAX);
                        let foreground = u16::from(coverage);
                        let background = u16::from(data[at + 3]);
                        data[at + 3] = (foreground
                            + (background * (maximum - foreground) + maximum / 2) / maximum)
                            as u8;
                    }
                }
                glyphs.push(glyph);
            });
            if failed {
                return None;
            }
        }
        Some(Drawn {
            data,
            batch: batch::Batch::pack([width, height], glyphs)?,
            ring: ring_plane.filter(|_| stroked),
        })
    }

    fn bounds(&self, metrics: &Metrics, halign: HAlign, valign: VAlign) -> Bounds {
        let height = self.font.line_metrics().height;
        let logical = Metrics { descent: height - metrics.ascent, line_height: height, ..*metrics };
        let size = [logical.width, logical.height()];
        let (x, y) = box_offset(&logical, halign, valign);
        Bounds { size, offset: [x + size[0] * 0.5, y + size[1] * 0.5] }
    }

    fn texture_of(width: u32, height: u32, drawn: Drawn, decor: Option<decor::Decor>) -> Texture {
        let Drawn { mut data, batch, ring } = drawn;
        if let Some(decor) = decor {
            decor.paint(&mut data, width as usize, ring.as_deref());
        }
        Texture {
            video: None,
            text_batch: decor.is_none().then_some(batch),
            pages: Vec::new(),
            system_texture: None,
            image_count: 1,
            width,
            height,
            img_width: width,
            img_height: height,
            pixels: std::sync::Arc::new(crate::tex::Pixels::rgba(width, height, data)),
            frames: Vec::new(),
            stream: None,
            clamp: true,
            nearest: false,
            component_mask: 0,
            format: crate::tex::TexFormat::Rgba8888,
        }
    }

    pub fn rasterize(&self, text: &str, halign: HAlign) -> Option<(Metrics, Texture)> {
        self.rasterize_mode(
            text,
            halign,
            Raster::of(RasterMode::Direct, &Value::Null, &Properties::new()),
        )
    }

    fn extent(&self, metrics: &Metrics, raster: Raster) -> Option<[f32; 2]> {
        let padding = raster.padding?;
        if raster.mode == RasterMode::Direct {
            return Some(direct_extent(metrics, raster.guard()));
        }
        Some([
            metrics.width + padding[0] * 2.0,
            self.font.line_metrics().height * metrics.lines.max(1) as f32 + padding[1] * 2.0,
        ])
    }

    fn raster_size(&self, metrics: &Metrics, raster: Raster) -> Option<[u32; 2]> {
        let size = self.extent(metrics, raster)?;
        if raster.mode == RasterMode::Direct {
            return Some(size.map(|edge| (edge as u32).clamp(1, MAX_TEXT_EDGE)));
        }
        if size.iter().any(|edge| !edge.is_finite() || *edge > MAX_TEXT_EDGE as f32) {
            return None;
        }
        let size = size.map(|edge| (edge as u32).max(1));
        raster.check_size(size)?;
        Some(size)
    }

    fn rasterize_mode(
        &self,
        text: &str,
        halign: HAlign,
        raster: Raster,
    ) -> Option<(Metrics, Texture)> {
        let metrics = self.measure(text)?;
        let [width, height] = self.raster_size(&metrics, raster)?;
        let canvas = Canvas {
            size: [width, height],
            box_width: metrics.width,
            origin: raster.origin()?,
            ring: raster.ring(),
        };
        let drawn = self.draw(text, halign, &metrics, &canvas)?;
        Some((metrics, Self::texture_of(width, height, drawn, raster.decor)))
    }

    fn render_fitted(
        &self,
        font: &std::sync::Arc<[u8]>,
        assets: &Assets,
        text: &str,
        placement: Placement,
    ) -> Option<Rendered> {
        let fit = self.fit(font, assets, text, placement.raster, 1.0)?;
        self.render_fit(&fit, text, placement)
    }

    fn fit(
        &self,
        font: &std::sync::Arc<[u8]>,
        assets: &Assets,
        text: &str,
        raster: Raster,
        room: f32,
    ) -> Option<Fit> {
        let extent = self.extent(&self.measure(text)?, raster)?;
        let scale = fit_scale([extent[0] * room, extent[1]]);
        if scale >= 1.0 {
            return Some(Fit { face: None, raster, extent: None });
        }
        let scaled = raster.scaled(scale);
        let mut fitted = Face::parse(font.clone(), self.font.em() * scale)?;
        fitted.load_fallbacks(assets, text);
        if !raster_fits(fitted.extent(&fitted.measure(text)?, scaled)?) {
            return None;
        }
        Some(Fit { face: Some(fitted), raster: scaled, extent: Some(extent) })
    }

    fn render_fit(&self, fit: &Fit, text: &str, placement: Placement) -> Option<Rendered> {
        let Placement { halign, valign, raster } = placement;
        let metrics = self.measure(text)?;
        let (drawn, texture) =
            fit.face.as_ref().unwrap_or(self).rasterize_mode(text, halign, fit.raster)?;
        Some(Rendered {
            texture,
            composite: Composite::of(&drawn, fit.raster.origin()?),
            offset: render_offset(&metrics, halign, valign, raster),
            bounds: self.bounds(&metrics, halign, valign),
            extent: fit.extent,
            metrics,
            live: None,
        })
    }

    fn rasterize_in(
        &self,
        text: &str,
        halign: HAlign,
        width: u32,
        height: u32,
        raster: Raster,
    ) -> Option<Texture> {
        raster.check_size([width, height])?;
        let metrics = self.measure(text)?;
        let measured = match raster.mode {
            RasterMode::Direct => metrics.height(),
            RasterMode::Effect => self.raster_size(&metrics, raster)?[1] as f32,
        };
        let padding = raster.padding?;
        let guard = raster.guard();
        let left = guard + padding[0];
        let top = ((height as f32 - measured) * 0.5).max(guard) + padding[1];
        let canvas = Canvas {
            size: [width, height],
            box_width: width as f32 - 2.0 * left,
            origin: [left, top],
            ring: raster.ring(),
        };
        let drawn = self.draw(text, halign, &metrics, &canvas)?;
        Some(Self::texture_of(width, height, drawn, raster.decor))
    }
}

pub fn render(
    pkg: &Package,
    assets: &Assets,
    object: &Value,
    props: &Properties,
    mode: RasterMode,
) -> Option<Rendered> {
    let mut text = crate::dynamic_text::local_now()
        .and_then(|now| crate::dynamic_text::resolve(object.get("text"), now))
        .or_else(|| text_value(object.get("text")))?;
    if text.chars().count() > MAX_TEXT_CHARS {
        text = text.chars().take(MAX_TEXT_CHARS).collect();
    }
    let em = em_of(object, props);
    let font_name = object.get("font").and_then(Value::as_str).unwrap_or("");
    let bytes = font_bytes(pkg, assets, font_name)?;
    let mut face = Face::parse(bytes.clone(), em)?;
    face.load_fallbacks(assets, &text);
    let text = TextLimits::of(object, props).apply(&face, &text)?;
    let halign = halign_of(object.get("horizontalalign"));
    let valign = valign_of(object.get("verticalalign"));
    let raster = Raster::of(mode, object, props);
    let placeholder = dynamic_placeholder(object);
    let room = if placeholder.is_some() { LIVE_HEADROOM } else { 1.0 };
    let fit = face.fit(&bytes, assets, &text, raster, room)?;
    let rendered = face.render_fit(&fit, &text, Placement { halign, valign, raster })?;
    let Some(placeholder) = placeholder else {
        return Some(rendered);
    };
    let Rendered { texture, composite, metrics, offset, bounds, extent, .. } = rendered;
    let stretch = extent.map_or([1.0; 2], |[width, height]| {
        [width / texture.width as f32, height / texture.height as f32]
    });
    let width = ((texture.width as f32 * LIVE_HEADROOM).ceil() as u32).clamp(1, MAX_TEXT_EDGE);
    let weekday = object
        .get("text")
        .and_then(|text| text.get("script"))
        .and_then(Value::as_str)
        .and_then(crate::dynamic_text::weekday_table);
    let clock = object.get("text").and_then(crate::dynamic_text::clock::Clock::from_text);
    let date = object.get("text").and_then(crate::dynamic_text::date::Date::from_text);
    let live = Prepared {
        face: std::cell::RefCell::new(fit.face.unwrap_or(face)),
        assets: assets.snapshot(),
        halign,
        width,
        height: texture.height,
        placeholder,
        raster: fit.raster,
        weekday,
        clock,
        date,
    };
    let Some(padded) = live.rasterize(&text) else {
        return Some(Rendered { texture, composite, metrics, offset, bounds, live: None, extent });
    };
    let slack = (padded.width as f32 - texture.width as f32) * 0.5;
    let offset = (offset.0 - slack * stretch[0], offset.1);
    let shift = match halign {
        HAlign::Left => 0.0,
        HAlign::Center => slack,
        HAlign::Right => slack * 2.0,
    };
    let composite =
        Composite { inset: [composite.inset[0] + shift, composite.inset[1]], ..composite };
    let extent = extent.map(|[_, height]| [padded.width as f32 * stretch[0], height]);
    Some(Rendered { texture: padded, composite, metrics, offset, bounds, live: Some(live), extent })
}

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RasterMode {
    Direct,
    Effect,
}

#[derive(Clone, Copy, PartialEq)]
struct Raster {
    mode: RasterMode,
    padding: Option<[f32; 2]>,
    decor: Option<decor::Decor>,
}

impl Raster {
    fn check_size(self, size: [u32; 2]) -> Option<()> {
        if self.mode == RasterMode::Effect {
            let bytes = crate::tex::PixelFormat::Rgba8.level_bytes(size[0], size[1])?;
            if bytes > MAX_RASTER_BYTES {
                return None;
            }
        }
        Some(())
    }

    fn scaled(self, scale: f32) -> Self {
        Self {
            padding: self.padding.map(|padding| padding.map(|edge| edge * scale)),
            decor: self.decor.map(|decor| decor.scaled(scale)),
            ..self
        }
    }

    fn guard(self) -> f32 {
        match self.mode {
            RasterMode::Direct => RASTER_GUARD + self.decor.map_or(0.0, decor::Decor::margin),
            RasterMode::Effect => 0.0,
        }
    }

    fn ring(self) -> Option<f32> {
        self.decor.and_then(decor::Decor::ring)
    }

    fn origin(self) -> Option<[f32; 2]> {
        Some(self.padding?.map(|padding| padding + self.guard()))
    }

    fn of(mode: RasterMode, object: &Value, props: &Properties) -> Self {
        let padding = if mode == RasterMode::Direct {
            Some([0.0; 2])
        } else {
            script::padding_of(object)
                .filter(|padding| padding.iter().all(|value| value.is_finite() && *value >= 0.0))
        };
        Self { mode, padding, decor: decor::Decor::of(object, props, em_of(object, props)) }
    }
}

fn render_offset(metrics: &Metrics, halign: HAlign, valign: VAlign, raster: Raster) -> (f32, f32) {
    let (x, y) = box_offset(metrics, halign, valign);
    let guard = RASTER_GUARD - raster.guard();
    let [horizontal, vertical] = raster.padding.expect("validated raster padding");
    (x + guard - horizontal, y + guard - vertical)
}
