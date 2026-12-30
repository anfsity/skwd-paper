use super::{FILL_LETTERBOX, FILL_PLAIN, FILL_TILE, FillMode, fill_uv_remap};
use std::fmt::{self, Display, Formatter};
use std::str::FromStr;

const RASTER_LIMIT: u32 = 8192;
const VIEW: &str = "view";
const WRAP: &str = "wrap";
const ASPECT: &str = "aspect";
const WHOLE_UV: [f32; 4] = [1.0, 1.0, 0.0, 0.0];
const TEXEL_CENTRE: f32 = 0.5;
const BILINEAR_TAPS: f32 = 2.0;
const EDGE_SLACK: f32 = 0.0001;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub uv: [f32; 4],
    pub wrap: bool,
    pub aspect: Option<f32>,
}

impl Default for View {
    fn default() -> Self {
        Self { uv: WHOLE_UV, wrap: false, aspect: None }
    }
}

impl View {
    pub fn placed(source: (u32, u32), output: (u32, u32), mode: FillMode) -> Self {
        let ([sx, sy], [ox, oy]) = fill_uv_remap(source.0, source.1, output.0, output.1, mode);
        Self::shown([sx, sy, ox, oy], mode)
    }

    pub fn shown(uv: [f32; 4], mode: FillMode) -> Self {
        Self { uv, wrap: mode == FillMode::Tile && uv != WHOLE_UV, aspect: None }
    }

    #[must_use]
    pub fn then(self, inner: Self) -> Self {
        let [sx, sy, ox, oy] = self.uv;
        let [ix, iy, jx, jy] = inner.uv;
        Self {
            uv: [sx * ix, sy * iy, ox + sx * jx, oy + sy * jy],
            wrap: self.wrap || inner.wrap,
            aspect: self.aspect.or(inner.aspect),
        }
    }

    pub fn crop([x, y, w, h]: [u32; 4], (width, height): (u32, u32)) -> Self {
        let (width, height) = (width.max(1) as f32, height.max(1) as f32);
        Self {
            uv: [w as f32 / width, h as f32 / height, x as f32 / width, y as f32 / height],
            ..Self::default()
        }
    }

    #[must_use]
    pub fn over(self, (width, height): (u32, u32)) -> Self {
        let Some(aspect) = self.aspect else { return self };
        let span = aspect * height.max(1) as f32 / width.max(1) as f32;
        let lens = Self { uv: [span, 1.0, (1.0 - span) * 0.5, 0.0], ..Self::default() };
        Self { aspect: None, ..lens.then(self) }
    }

    #[must_use]
    pub fn inverse(self) -> Self {
        let [sx, sy, ox, oy] = self.uv;
        Self { uv: [sx.recip(), sy.recip(), -ox / sx, -oy / sy], ..Self::default() }
    }

    pub fn fill_flag(self) -> i32 {
        let [sx, sy, ox, oy] = self.uv;
        let spills = |span: f32, offset: f32| {
            let (span, offset) = upright(span, offset);
            offset < -EDGE_SLACK || offset + span > 1.0 + EDGE_SLACK
        };
        if self.wrap {
            FILL_TILE
        } else if spills(sx, ox) || spills(sy, oy) {
            FILL_LETTERBOX
        } else {
            FILL_PLAIN
        }
    }

    pub fn raster(self, (width, height): (u32, u32)) -> (u32, u32) {
        let side = |size: u32, span: f32| {
            ((size as f32 * span.abs()).round().max(1.0) as u32).min(RASTER_LIMIT)
        };
        (side(width, self.uv[0]), side(height, self.uv[1]))
    }

    pub fn window(self, (width, height): (u32, u32), limit: (u32, u32)) -> [u32; 4] {
        let [sx, sy, ox, oy] = self.uv;
        let (x, w) = self.texels(width, [sx, ox], limit.0);
        let (y, h) = self.texels(height, [sy, oy], limit.1);
        [x, y, w, h]
    }

    fn texels(self, size: u32, [span, offset]: [f32; 2], limit: u32) -> (u32, u32) {
        let (span, offset) = upright(span, offset);
        if span >= 1.0 || (self.wrap && (offset < 0.0 || offset + span > 1.0)) {
            return (0, size);
        }
        let floor = |at: f32| (at * size as f32 - TEXEL_CENTRE).floor();
        let first = (floor(offset).max(0.0) as u32).min(size.saturating_sub(1));
        let end = ((floor(offset + span) + BILINEAR_TAPS).max(0.0) as u32).min(size).max(first + 1);
        let len = (end - first).min(limit.max(1));
        (first + (end - first - len) / 2, len)
    }
}

impl Display for View {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        let [sx, sy, ox, oy] = self.uv;
        write!(formatter, "{VIEW} {sx} {sy} {ox} {oy}")?;
        if self.wrap {
            write!(formatter, " {WRAP}")?;
        }
        if let Some(aspect) = self.aspect {
            write!(formatter, " {ASPECT} {aspect}")?;
        }
        Ok(())
    }
}

impl FromStr for View {
    type Err = ();

    fn from_str(text: &str) -> Result<Self, ()> {
        let mut words = text.split_whitespace();
        if words.next() != Some(VIEW) {
            return Err(());
        }
        let mut view = Self::default();
        for value in &mut view.uv {
            *value = words.next().and_then(finite).ok_or(())?;
        }
        if view.uv[..2].contains(&0.0) {
            return Err(());
        }
        while let Some(word) = words.next() {
            match word {
                WRAP => view.wrap = true,
                ASPECT => {
                    let aspect = words.next().and_then(finite).filter(|&aspect| aspect > 0.0);
                    view.aspect = Some(aspect.ok_or(())?);
                }
                _ => return Err(()),
            }
        }
        Ok(view)
    }
}

fn upright(span: f32, offset: f32) -> (f32, f32) {
    if span < 0.0 { (-span, offset + span) } else { (span, offset) }
}

fn finite(word: &str) -> Option<f32> {
    word.parse().ok().filter(|value: &f32| value.is_finite())
}

#[cfg(test)]
#[path = "view_tests.rs"]
mod tests;
