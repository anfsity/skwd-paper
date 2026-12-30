use super::{
    FLAG_IS_GIF, MAX_STREAMED_BYTES, MAX_TEX_PAYLOAD_BYTES, PixelFormat, Span, Tex, TexFormat,
    TexFrame,
};
use anyhow::{Context, Result, anyhow, bail};
use std::os::unix::fs::FileExt;

const CHANNELS: usize = 4;

pub type Origin = (std::sync::Arc<std::fs::File>, u64);

enum Packed {
    Held(Vec<u8>),
    Filed { file: std::sync::Arc<std::fs::File>, offset: u64, length: usize },
}

pub struct Cell {
    pub width: u32,
    pub height: u32,
    pub format: PixelFormat,
    packed: Packed,
}

impl Cell {
    pub fn pack(width: u32, height: u32, rgba: &[u8]) -> Self {
        let packed = Packed::Held(lz4_flex::block::compress(rgba));
        Self { width, height, format: PixelFormat::Rgba8, packed }
    }

    fn sheet(
        data: &[u8],
        span: &Span,
        format: PixelFormat,
        origin: Option<&Origin>,
    ) -> Result<Self> {
        let bytes = format
            .level_bytes(span.width, span.height)
            .ok_or_else(|| anyhow!("sprite sheet size invalid"))?;
        let raw = span
            .offset
            .checked_add(span.length)
            .and_then(|end| data.get(span.offset..end))
            .ok_or_else(|| anyhow!("sprite sheet outside its texture"))?;
        let packed = match (span.unpacked, origin) {
            (Some(length), Some((file, base))) if length == bytes => Packed::Filed {
                file: file.clone(),
                offset: base + span.offset as u64,
                length: span.length,
            },
            (Some(length), None) if length == bytes => Packed::Held(raw.to_vec()),
            (None, _) if raw.len() >= bytes => {
                Packed::Held(lz4_flex::block::compress(&raw[..bytes]))
            }
            _ => bail!("sprite sheet holds the wrong byte count"),
        };
        Ok(Self { width: span.width, height: span.height, format, packed })
    }

    pub fn bytes(&self) -> usize {
        self.format.level_bytes(self.width, self.height).unwrap_or(0)
    }

    pub fn packed_bytes(&self) -> usize {
        match &self.packed {
            Packed::Held(packed) => packed.len(),
            Packed::Filed { .. } => 0,
        }
    }

    pub fn unpack(&self, out: &mut Vec<u8>) -> Result<()> {
        out.resize(self.bytes(), 0);
        let packed = match &self.packed {
            Packed::Held(packed) => std::borrow::Cow::Borrowed(packed),
            Packed::Filed { file, offset, length } => {
                let mut bytes = vec![0; *length];
                file.read_exact_at(&mut bytes, *offset).context("read sprite sheet")?;
                std::borrow::Cow::Owned(bytes)
            }
        };
        let written =
            lz4_flex::block::decompress_into(&packed, out).map_err(|err| anyhow!("lz4: {err}"))?;
        if written != out.len() {
            bail!("sprite cell holds {written} of {} bytes", out.len());
        }
        Ok(())
    }
}

pub struct Sprite {
    pub tex: Tex,
    pub cells: Vec<Cell>,
    pub sheets: bool,
}

pub fn pack(data: &[u8], threshold: usize, origin: Option<&Origin>) -> Result<Option<Sprite>> {
    let (tex, spans) = super::locate(data)?;
    let unpacked: usize = spans.iter().filter_map(|spans| spans.first()).map(Span::size).sum();
    if !streamable(&tex, &spans) || unpacked <= threshold {
        return Ok(None);
    }
    if unpacked > MAX_STREAMED_BYTES {
        bail!("streamed sprite unpacks to {unpacked} bytes; limit is {MAX_STREAMED_BYTES}");
    }
    if let Some(format) = sheet_format(&tex, &spans) {
        let cells = spans
            .iter()
            .map(|levels| Cell::sheet(data, &levels[0], format, origin))
            .collect::<Result<Vec<_>>>()?;
        if cells.iter().map(Cell::packed_bytes).sum::<usize>() > MAX_TEX_PAYLOAD_BYTES {
            bail!("streamed sprite packs past {MAX_TEX_PAYLOAD_BYTES} bytes");
        }
        return Ok(Some(Sprite { tex, cells, sheets: true }));
    }
    let mut cells: Vec<Option<Cell>> = tex.frames.iter().map(|_| None).collect();
    let mut packed = 0;
    for (image, spans) in spans.iter().enumerate() {
        let span = spans.first().ok_or_else(|| anyhow!("sprite sheet {image} has no level"))?;
        let sheet = span.read(data)?;
        for (cell, frame) in cells.iter_mut().zip(&tex.frames) {
            if usize::try_from(frame.image_id).ok() == Some(image) {
                let packed_cell = cut(&sheet, span, frame)?;
                packed += packed_cell.packed_bytes();
                if packed > MAX_TEX_PAYLOAD_BYTES {
                    bail!("streamed sprite packs past {MAX_TEX_PAYLOAD_BYTES} bytes");
                }
                *cell = Some(packed_cell);
            }
        }
    }
    let cells = cells
        .into_iter()
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| anyhow!("sprite frame names a missing sheet"))?;
    Ok(Some(Sprite { tex, cells, sheets: false }))
}

pub(super) fn streamable(tex: &Tex, spans: &[Vec<Span>]) -> bool {
    let animated = tex.meta.flags & FLAG_IS_GIF != 0
        && tex.meta.free_image_format.is_none_or(|format| format < 0)
        && spans.iter().all(|spans| spans.len() == 1);
    let cells = tex.meta.format == TexFormat::Rgba8888
        && tex.frames.first().is_some_and(|first| {
            tex.frames.iter().all(|frame| whole(frame) && frame.size() == first.size())
        });
    animated && (cells || sheet_format(tex, spans).is_some())
}

fn sheet_format(tex: &Tex, spans: &[Vec<Span>]) -> Option<PixelFormat> {
    let format = PixelFormat::of(tex.meta.format).filter(|format| format.compressed())?;
    let first = spans.first()?.first()?;
    spans
        .iter()
        .all(|levels| {
            levels
                .first()
                .is_some_and(|span| (span.width, span.height) == (first.width, first.height))
        })
        .then_some(format)
}

fn whole(frame: &TexFrame) -> bool {
    frame.frame_time.is_finite()
        && frame.width_y == 0.0
        && frame.height_x == 0.0
        && frame.width > 0.0
        && frame.height > 0.0
        && [frame.x, frame.y, frame.width, frame.height]
            .iter()
            .all(|value| value.is_finite() && *value >= 0.0 && value.fract() == 0.0)
}

impl Span {
    fn size(&self) -> usize {
        self.unpacked.unwrap_or(self.length)
    }

    fn read(&self, data: &[u8]) -> Result<Vec<u8>> {
        let bytes = self
            .offset
            .checked_add(self.length)
            .and_then(|end| data.get(self.offset..end))
            .ok_or_else(|| anyhow!("sprite sheet outside its texture"))?;
        let sheet = match self.unpacked {
            Some(length) => {
                lz4_flex::block::decompress(bytes, length).map_err(|err| anyhow!("lz4: {err}"))?
            }
            None => bytes.to_vec(),
        };
        let needed = self.width as usize * self.height as usize * CHANNELS;
        if sheet.len() < needed {
            bail!("sprite sheet holds {} of {needed} bytes", sheet.len());
        }
        Ok(sheet)
    }
}

fn cut(sheet: &[u8], span: &Span, frame: &TexFrame) -> Result<Cell> {
    let fits = |start: f32, length: f32, limit: u32| start + length <= limit as f32;
    if !fits(frame.x, frame.width, span.width) || !fits(frame.y, frame.height, span.height) {
        bail!("sprite frame outside its sheet");
    }
    let [x, y, width, height] =
        [frame.x, frame.y, frame.width, frame.height].map(|value| value as usize);
    let stride = span.width as usize * CHANNELS;
    let mut cell = Vec::with_capacity(width * height * CHANNELS);
    for row in y..y + height {
        let start = row * stride + x * CHANNELS;
        cell.extend_from_slice(&sheet[start..start + width * CHANNELS]);
    }
    Ok(Cell::pack(width as u32, height as u32, &cell))
}

#[cfg(test)]
#[path = "stream_tests.rs"]
pub(crate) mod tests;
