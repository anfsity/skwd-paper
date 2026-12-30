use image::{ImageBuffer, Pixel};

const QUARTER_DEGREES: f64 = 90.0;
const TURNS: [Turn; 4] = [Turn::Upright, Turn::Right, Turn::Half, Turn::Left];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(i32)]
pub enum Turn {
    #[default]
    Upright,
    Right,
    Half,
    Left,
}

impl Turn {
    pub fn from_degrees(clockwise: f64) -> Self {
        if !clockwise.is_finite() {
            return Self::Upright;
        }
        let quarters = (clockwise / QUARTER_DEGREES).round() as i64;
        TURNS[quarters.rem_euclid(TURNS.len() as i64) as usize]
    }

    pub fn from_matrix(matrix: &[i32]) -> Self {
        let [xx, xy, _, yx, yy, ..] = *matrix else { return Self::Upright };
        let [xx, xy, yx, yy] = [xx, xy, yx, yy].map(f64::from);
        if xx * yy <= xy * yx {
            return Self::Upright;
        }
        Self::from_degrees((xy / xy.hypot(yy)).atan2(xx / xx.hypot(yx)).to_degrees())
    }

    #[must_use]
    pub fn size(self, (width, height): (u32, u32)) -> (u32, u32) {
        match self {
            Self::Upright | Self::Half => (width, height),
            Self::Right | Self::Left => (height, width),
        }
    }

    pub fn rect(self, [x, y, w, h]: [u32; 4], (width, height): (u32, u32)) -> [u32; 4] {
        let right = width.saturating_sub(x + w);
        let below = height.saturating_sub(y + h);
        match self {
            Self::Upright => [x, y, w, h],
            Self::Right => [below, x, h, w],
            Self::Half => [right, below, w, h],
            Self::Left => [y, right, h, w],
        }
    }

    pub fn apply<P: Pixel + 'static>(
        self,
        image: ImageBuffer<P, Vec<P::Subpixel>>,
    ) -> ImageBuffer<P, Vec<P::Subpixel>> {
        match self {
            Self::Upright => image,
            Self::Right => image::imageops::rotate90(&image),
            Self::Half => image::imageops::rotate180(&image),
            Self::Left => image::imageops::rotate270(&image),
        }
    }
}

#[cfg(test)]
#[path = "turn_tests.rs"]
mod tests;
