use std::io::{self, BufRead, ErrorKind, Read, Write};
use std::path::Path;

const CHANNELS: usize = 4;
const RGB_CHANNELS: usize = 3;
const WRITE_BUFFER: usize = 64 * 1024;
const READ_BUFFER: usize = 64 * 1024;
const MAGIC: &str = "P6";
const MAX_VALUE: &str = "255";
const COMMENT: u8 = b'#';
const NOTE_MARK: &str = "# ";
const NOTE_LIMIT: u64 = 256;
const STAGING_MARK: &str = ".";

pub fn write_rgba(
    path: &Path,
    (width, height): (u32, u32),
    pixels: &[u8],
    note: Option<&str>,
) -> io::Result<()> {
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|count| count.checked_mul(CHANNELS))
        .ok_or_else(|| io::Error::other("frame too large"))?;
    if pixels.len() < expected {
        return Err(io::Error::other("freeze-frame RGBA payload is truncated"));
    }
    let mut temporary = staging(path)?;
    let mut writer = io::BufWriter::with_capacity(WRITE_BUFFER, temporary.as_file_mut());
    writeln!(writer, "{MAGIC}")?;
    if let Some(note) = note {
        if note.contains(['\n', '\r']) {
            return Err(io::Error::other("snapshot note spans lines"));
        }
        writeln!(writer, "{NOTE_MARK}{note}")?;
    }
    write!(writer, "{width} {height}\n255\n")?;
    for pixel in pixels[..expected].chunks_exact(CHANNELS) {
        writer.write_all(&pixel[..RGB_CHANNELS])?;
    }
    writer.flush()?;
    drop(writer);
    temporary.persist_noclobber(path).map_err(|error| error.error)?;
    Ok(())
}

pub fn read_note(path: &Path) -> Option<String> {
    let file = std::fs::File::open(path).ok()?;
    let mut header = io::BufReader::new(file.take(NOTE_LIMIT));
    let mut line = String::new();
    header.read_line(&mut line).ok()?;
    if line.trim_end() != MAGIC {
        return None;
    }
    line.clear();
    header.read_line(&mut line).ok()?;
    line.strip_prefix(NOTE_MARK).map(|note| note.trim_end().to_owned())
}

pub fn read_rgba(path: &Path) -> io::Result<(u32, u32, Vec<u8>)> {
    let file = std::fs::File::open(path)?;
    let available = file.metadata()?.len();
    let mut reader = io::BufReader::with_capacity(READ_BUFFER, file);
    if token(&mut reader)? != MAGIC {
        return Err(io::Error::new(ErrorKind::InvalidData, "not a P6 snapshot"));
    }
    let [width, height] = [number(&mut reader)?, number(&mut reader)?];
    if token(&mut reader)? != MAX_VALUE {
        return Err(io::Error::new(ErrorKind::InvalidData, "snapshot depth unsupported"));
    }
    let row = width as usize * RGB_CHANNELS;
    if width == 0 || height == 0 || (row as u64).saturating_mul(u64::from(height)) > available {
        return Err(io::Error::new(ErrorKind::InvalidData, "snapshot size mismatch"));
    }
    let mut pixels = vec![u8::MAX; width as usize * height as usize * CHANNELS];
    let mut line = vec![0; row];
    for target in pixels.chunks_exact_mut(width as usize * CHANNELS) {
        reader.read_exact(&mut line)?;
        for (rgb, rgba) in line.chunks_exact(RGB_CHANNELS).zip(target.chunks_exact_mut(CHANNELS)) {
            rgba[..RGB_CHANNELS].copy_from_slice(rgb);
        }
    }
    Ok((width, height, pixels))
}

fn number(reader: &mut impl BufRead) -> io::Result<u32> {
    token(reader)?
        .parse()
        .map_err(|_| io::Error::new(ErrorKind::InvalidData, "snapshot size unreadable"))
}

fn token(reader: &mut impl BufRead) -> io::Result<String> {
    let mut token = String::new();
    let mut comment = false;
    for byte in reader.bytes() {
        let byte = byte?;
        match byte {
            COMMENT if token.is_empty() => comment = true,
            b'\n' | b'\r' if comment => comment = false,
            _ if comment => {}
            _ if byte.is_ascii_whitespace() => {
                if !token.is_empty() {
                    return Ok(token);
                }
            }
            _ => token.push(char::from(byte)),
        }
    }
    Err(io::Error::new(ErrorKind::UnexpectedEof, "snapshot header truncated"))
}

fn staging(path: &Path) -> io::Result<tempfile::NamedTempFile> {
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(io::Error::other("freeze-frame path has no parent"));
    };
    let mut prefix = name.to_owned();
    prefix.push(STAGING_MARK);
    tempfile::Builder::new().prefix(&prefix).tempfile_in(parent)
}

pub fn write_error(path: &Path, message: &str) -> io::Result<()> {
    let mut temporary = staging(path)?;
    temporary.write_all(message.as_bytes())?;
    temporary.persist_noclobber(path).map_err(|error| error.error)?;
    Ok(())
}

#[cfg(test)]
#[path = "snapshot_tests.rs"]
mod tests;
