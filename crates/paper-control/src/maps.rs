use crate::artifact::MAX_DIMENSION;
use crate::{DepthPlane, DepthRange, DrawingStroke};
use std::fs::File;
use std::io::{self, ErrorKind};
#[cfg(unix)]
use std::os::unix::fs::FileExt;
#[cfg(windows)]
use std::os::windows::fs::FileExt;
use std::path::Path;

fn read_exact_at(file: &File, mut buf: &mut [u8], mut offset: u64) -> io::Result<()> {
    #[cfg(unix)]
    {
        file.read_exact_at(buf, offset)
    }
    #[cfg(windows)]
    {
        while !buf.is_empty() {
            let n = file.seek_read(buf, offset)?;
            if n == 0 {
                return Err(io::Error::new(
                    ErrorKind::UnexpectedEof,
                    "failed to fill whole buffer",
                ));
            }
            buf = &mut buf[n..];
            offset += n as u64;
        }
        Ok(())
    }
}

pub const MAPS_VERSION: u32 = 1;
pub const STAGE_BYTES: usize = 32;
const MAGIC: [u8; 4] = *b"SKWM";
const HEADER_BYTES: usize = 12;
const ENTRY_BYTES: usize = 60;
const OFFSET_AT: usize = 12;
const MAX_SECTIONS: usize = 16;
const RANGE_BYTES: u32 = 24;
const STROKES_LIMIT: u32 = 64 * 1024 * 1024;
const LEVEL: i32 = 9;
const WORD: usize = size_of::<u32>();
const WIDE: usize = size_of::<u64>();

pub type Stage = [u8; STAGE_BYTES];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapKind {
    Depth = 1,
    Range = 2,
    Sky = 3,
    Field = 4,
    Ink = 5,
    Matte = 6,
    Strokes = 7,
}

const KINDS: [MapKind; 7] = [
    MapKind::Depth,
    MapKind::Range,
    MapKind::Sky,
    MapKind::Field,
    MapKind::Ink,
    MapKind::Matte,
    MapKind::Strokes,
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plane<T> {
    pub size: [u32; 2],
    pub data: Vec<T>,
}

pub enum Section<'a> {
    Depth(&'a DepthPlane),
    Field(&'a Plane<u16>),
    Ink(&'a Plane<u8>),
    Matte(&'a Plane<u8>),
    Strokes(&'a [DrawingStroke]),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Corruption {
    Magic,
    Empty,
    RangeShape,
    StrokesShape,
    Placement,
    Repeated,
    SkySize,
    Strokes,
    Frame,
    Range,
}

#[derive(Debug)]
pub enum MapsError {
    Io(io::Error),
    Corrupt(Corruption),
    Truncated,
    Oversized,
    Version(u32),
    Missing(MapKind),
}

impl std::fmt::Display for MapsError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(formatter, "prepared maps unreadable: {error}"),
            Self::Corrupt(reason) => write!(formatter, "prepared maps corrupt: {reason:?}"),
            Self::Truncated => write!(formatter, "prepared maps truncated"),
            Self::Oversized => write!(formatter, "prepared maps oversized"),
            Self::Version(version) => write!(formatter, "prepared maps version {version}"),
            Self::Missing(kind) => write!(formatter, "prepared maps lack {kind:?}"),
        }
    }
}

impl std::error::Error for MapsError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for MapsError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl MapKind {
    fn tagged(tag: u32) -> Option<Self> {
        KINDS.into_iter().find(|kind| *kind as u32 == tag)
    }

    fn sample(self) -> usize {
        match self {
            Self::Depth | Self::Sky | Self::Field => size_of::<u16>(),
            Self::Range | Self::Ink | Self::Matte | Self::Strokes => size_of::<u8>(),
        }
    }

    fn fits(self, [width, height]: [u32; 2]) -> Result<(), MapsError> {
        let plane = width > MAX_DIMENSION || height > MAX_DIMENSION;
        match self {
            _ if width == 0 || height == 0 => Err(MapsError::Corrupt(Corruption::Empty)),
            Self::Range if [width, height] != [RANGE_BYTES, 1] => {
                Err(MapsError::Corrupt(Corruption::RangeShape))
            }
            Self::Strokes if height != 1 => Err(MapsError::Corrupt(Corruption::StrokesShape)),
            Self::Strokes if width > STROKES_LIMIT => Err(MapsError::Oversized),
            Self::Depth | Self::Sky | Self::Field | Self::Ink | Self::Matte if plane => {
                Err(MapsError::Oversized)
            }
            _ => Ok(()),
        }
    }
}

struct Entry {
    kind: MapKind,
    size: [u32; 2],
    offset: u64,
    stored: u64,
}

impl Entry {
    fn raw(&self) -> usize {
        self.size[0] as usize * self.size[1] as usize * self.kind.sample()
    }
}

pub struct PreparedMaps {
    file: File,
    entries: Vec<Entry>,
}

impl PreparedMaps {
    pub fn open(path: &Path) -> Result<Self, MapsError> {
        let file = File::open(path)?;
        let length = file.metadata()?.len();
        let header = read(&file, 0, HEADER_BYTES, length)?;
        if header[..MAGIC.len()] != MAGIC {
            return Err(MapsError::Corrupt(Corruption::Magic));
        }
        let version = word(&header, MAGIC.len());
        if version != MAPS_VERSION {
            return Err(MapsError::Version(version));
        }
        let count = word(&header, MAGIC.len() + WORD) as usize;
        if count > MAX_SECTIONS {
            return Err(MapsError::Oversized);
        }
        let table = read(&file, HEADER_BYTES as u64, count * ENTRY_BYTES, length)?;
        let start = (HEADER_BYTES + table.len()) as u64;
        let mut entries: Vec<Entry> = Vec::with_capacity(count);
        for row in table.chunks_exact(ENTRY_BYTES) {
            let size = [word(row, WORD), word(row, 2 * WORD)];
            let (offset, stored) = (wide(row, OFFSET_AT), wide(row, OFFSET_AT + WIDE));
            if offset.checked_add(stored).is_none_or(|end| end > length) {
                return Err(MapsError::Truncated);
            }
            if offset < start || stored == 0 {
                return Err(MapsError::Corrupt(Corruption::Placement));
            }
            let Some(kind) = MapKind::tagged(word(row, 0)) else { continue };
            kind.fits(size)?;
            let entry = Entry { kind, size, offset, stored };
            if stored > zstd::zstd_safe::compress_bound(entry.raw()) as u64 {
                return Err(MapsError::Oversized);
            }
            if entries.iter().any(|seen| seen.kind == kind) {
                return Err(MapsError::Corrupt(Corruption::Repeated));
            }
            entries.push(entry);
        }
        Ok(Self { file, entries })
    }

    pub fn field(&self) -> Result<Plane<u16>, MapsError> {
        self.words(MapKind::Field)
    }

    pub fn ink(&self) -> Result<Plane<u8>, MapsError> {
        self.bytes(MapKind::Ink)
    }

    pub fn matte(&self) -> Result<Plane<u8>, MapsError> {
        self.bytes(MapKind::Matte)
    }

    pub fn depth(&self) -> Result<DepthPlane, MapsError> {
        let plane = self.words(MapKind::Depth)?;
        let range = range(&self.bytes(MapKind::Range)?.data)?;
        let sky = match self.words(MapKind::Sky) {
            Err(MapsError::Missing(_)) => None,
            sky => Some(sky?),
        };
        if sky.as_ref().is_some_and(|sky| sky.size != plane.size) {
            return Err(MapsError::Corrupt(Corruption::SkySize));
        }
        Ok(DepthPlane { plane, sky, range })
    }

    pub fn strokes(&self) -> Result<Vec<DrawingStroke>, MapsError> {
        DrawingStroke::decode(&self.bytes(MapKind::Strokes)?.data)
            .map_err(|_| MapsError::Corrupt(Corruption::Strokes))
    }

    fn words(&self, kind: MapKind) -> Result<Plane<u16>, MapsError> {
        let (size, bytes) = self.section(kind)?;
        Ok(Plane { size, data: unfilter(size, &bytes) })
    }

    fn bytes(&self, kind: MapKind) -> Result<Plane<u8>, MapsError> {
        let (size, data) = self.section(kind)?;
        Ok(Plane { size, data })
    }

    fn section(&self, kind: MapKind) -> Result<([u32; 2], Vec<u8>), MapsError> {
        let entry =
            self.entries.iter().find(|entry| entry.kind == kind).ok_or(MapsError::Missing(kind))?;
        let mut packed = vec![0; entry.stored as usize];
        read_exact_at(&self.file, &mut packed, entry.offset)?;
        let raw = entry.raw();
        match zstd::zstd_safe::get_frame_content_size(&packed) {
            Ok(Some(size)) if size > raw as u64 => return Err(MapsError::Oversized),
            Ok(Some(size)) if size < raw as u64 => return Err(MapsError::Truncated),
            Ok(Some(_)) => {}
            _ => return Err(MapsError::Corrupt(Corruption::Frame)),
        }
        let data = zstd::bulk::decompress(&packed, raw)
            .map_err(|_| MapsError::Corrupt(Corruption::Frame))?;
        if data.len() != raw {
            return Err(MapsError::Truncated);
        }
        Ok((entry.size, data))
    }
}

pub fn encode(sections: &[(Section<'_>, Stage)]) -> io::Result<Vec<u8>> {
    let mut parts = Vec::new();
    for (section, stage) in sections {
        match section {
            Section::Depth(depth) => {
                parts.push((MapKind::Depth, words(&depth.plane)?, *stage));
                let range = Plane { size: [RANGE_BYTES, 1], data: range_bytes(&depth.range) };
                parts.push((MapKind::Range, range, *stage));
                if let Some(sky) = &depth.sky {
                    parts.push((MapKind::Sky, words(sky)?, *stage));
                }
            }
            Section::Field(field) => parts.push((MapKind::Field, words(field)?, *stage)),
            Section::Ink(ink) => parts.push((MapKind::Ink, checked(ink)?.clone(), *stage)),
            Section::Matte(matte) => parts.push((MapKind::Matte, checked(matte)?.clone(), *stage)),
            Section::Strokes(strokes) => {
                let data = DrawingStroke::encode(strokes);
                parts.push((
                    MapKind::Strokes,
                    Plane { size: [data.len() as u32, 1], data },
                    *stage,
                ));
            }
        }
    }
    let mut table = Vec::with_capacity(HEADER_BYTES + parts.len() * ENTRY_BYTES);
    table.extend_from_slice(&MAGIC);
    table.extend_from_slice(&MAPS_VERSION.to_le_bytes());
    table.extend_from_slice(&(parts.len() as u32).to_le_bytes());
    let mut payload = Vec::new();
    let start = HEADER_BYTES + parts.len() * ENTRY_BYTES;
    for (kind, plane, stage) in parts {
        kind.fits(plane.size).map_err(|error| io::Error::new(ErrorKind::InvalidInput, error))?;
        let packed = zstd::bulk::compress(&plane.data, LEVEL)?;
        table.extend_from_slice(&(kind as u32).to_le_bytes());
        table.extend_from_slice(&plane.size[0].to_le_bytes());
        table.extend_from_slice(&plane.size[1].to_le_bytes());
        table.extend_from_slice(&((start + payload.len()) as u64).to_le_bytes());
        table.extend_from_slice(&(packed.len() as u64).to_le_bytes());
        table.extend_from_slice(&stage);
        payload.extend_from_slice(&packed);
    }
    table.extend_from_slice(&payload);
    Ok(table)
}

fn checked<T>(plane: &Plane<T>) -> io::Result<&Plane<T>> {
    let [width, height] = plane.size;
    if plane.data.len() != width as usize * height as usize {
        return Err(io::Error::new(ErrorKind::InvalidInput, "map size mismatch"));
    }
    Ok(plane)
}

fn words(plane: &Plane<u16>) -> io::Result<Plane<u8>> {
    let plane = checked(plane)?;
    Ok(Plane { size: plane.size, data: filter(plane.size[0] as usize, &plane.data) })
}

fn filter(width: usize, words: &[u16]) -> Vec<u8> {
    let count = words.len();
    let mut bytes = vec![0; size_of_val(words)];
    for (idx, &value) in words.iter().enumerate() {
        let column = idx % width;
        let up = if idx >= width { words[idx - width] } else { 0 };
        let left = if column > 0 { words[idx - 1] } else { 0 };
        let corner = if idx >= width && column > 0 { words[idx - width - 1] } else { 0 };
        let residual = value.wrapping_sub(left.wrapping_add(up).wrapping_sub(corner));
        let zigzag = (residual << 1) ^ 0u16.wrapping_sub(residual >> (u16::BITS - 1));
        let [low, high] = zigzag.to_le_bytes();
        bytes[idx] = low;
        bytes[count + idx] = high;
    }
    bytes
}

fn unfilter([width, height]: [u32; 2], bytes: &[u8]) -> Vec<u16> {
    let (width, count) = (width as usize, width as usize * height as usize);
    let mut words = vec![0u16; count];
    for start in (0..count).step_by(width) {
        let mut run = 0u16;
        for idx in start..start + width {
            let zigzag = u16::from_le_bytes([bytes[idx], bytes[count + idx]]);
            run = run.wrapping_add((zigzag >> 1) ^ 0u16.wrapping_sub(zigzag & 1));
            words[idx] = run;
        }
        if start >= width {
            for idx in start..start + width {
                words[idx] = words[idx].wrapping_add(words[idx - width]);
            }
        }
    }
    words
}

fn range_bytes(range: &DepthRange) -> Vec<u8> {
    [
        range.least.to_bits(),
        range.reach.to_bits(),
        range.timing[0],
        range.timing[1],
        range.low.to_bits(),
        range.span.to_bits(),
    ]
    .into_iter()
    .flat_map(u32::to_le_bytes)
    .collect()
}

fn range(bytes: &[u8]) -> Result<DepthRange, MapsError> {
    let words: Vec<u32> = (0..bytes.len()).step_by(WORD).map(|at| word(bytes, at)).collect();
    let [least, reach, columns, rows, low, span] = words[..] else {
        return Err(MapsError::Corrupt(Corruption::RangeShape));
    };
    let [least, reach, low, span] = [least, reach, low, span].map(f32::from_bits);
    let range = DepthRange { least, reach, timing: [columns, rows], low, span };
    let positive = |value: f32| value.is_finite() && value > 0.0;
    if range.least.is_finite()
        && range.low.is_finite()
        && positive(range.reach)
        && positive(range.span)
        && crate::artifact::sides(&range.timing)
    {
        Ok(range)
    } else {
        Err(MapsError::Corrupt(Corruption::Range))
    }
}

fn read(file: &File, offset: u64, length: usize, limit: u64) -> Result<Vec<u8>, MapsError> {
    if offset + length as u64 > limit {
        return Err(MapsError::Truncated);
    }
    let mut bytes = vec![0; length];
    read_exact_at(file, &mut bytes, offset)?;
    Ok(bytes)
}

fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + WORD].try_into().expect("word size"))
}

fn wide(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + WIDE].try_into().expect("wide size"))
}

#[cfg(test)]
#[path = "maps_tests.rs"]
mod tests;
