use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

pub const MAX_ENTRIES: usize = 32_768;
pub const MAX_DOCUMENT_BYTES: usize = 64 * 1024 * 1024;
const MAX_VERSION_BYTES: usize = 32;
const MAX_PATH_BYTES: usize = 4096;
const MAGIC: &str = "PKGV";
const SCENE_DOCUMENTS: [&str; 2] = ["scene.json", "gifscene.json"];
const FILE_FIELD: &str = "file";

pub struct PkgEntry {
    pub path: String,
    pub offset: usize,
    pub len: usize,
}

pub struct PkgIndex {
    pub version: String,
    pub entries: Vec<PkgEntry>,
    pub data_start: usize,
}

impl PkgIndex {
    #[must_use]
    pub fn entry(&self, path: &str) -> Option<&PkgEntry> {
        self.entries
            .iter()
            .find(|entry| entry.path == path)
            .or_else(|| self.entries.iter().find(|entry| entry.path.eq_ignore_ascii_case(path)))
    }
}

fn invalid(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn word(reader: &mut impl Read) -> io::Result<u32> {
    let mut bytes = [0; size_of::<u32>()];
    reader.read_exact(&mut bytes)?;
    Ok(u32::from_le_bytes(bytes))
}

fn text(reader: &mut impl Read, cap: usize) -> io::Result<(String, usize)> {
    let len = word(reader)? as usize;
    if len > cap {
        return Err(invalid(format!("string length {len} exceeds cap {cap}")));
    }
    let mut bytes = vec![0; len];
    reader.read_exact(&mut bytes)?;
    Ok((String::from_utf8_lossy(&bytes).into_owned(), size_of::<u32>() + len))
}

pub fn read_index(reader: &mut impl Read) -> io::Result<PkgIndex> {
    let (version, mut data_start) = text(reader, MAX_VERSION_BYTES)?;
    if !version.starts_with(MAGIC) {
        return Err(invalid(format!("bad pkg magic {version:?}")));
    }
    let count = word(reader)? as usize;
    if count > MAX_ENTRIES {
        return Err(invalid(format!("implausible entry count {count}")));
    }
    data_start += size_of::<u32>();
    let mut entries = Vec::with_capacity(count.min(4096));
    for _ in 0..count {
        let (path, consumed) = text(reader, MAX_PATH_BYTES)?;
        let offset = word(reader)? as usize;
        let len = word(reader)? as usize;
        data_start += consumed + 2 * size_of::<u32>();
        entries.push(PkgEntry { path, offset, len });
    }
    Ok(PkgIndex { version, entries, data_start })
}

pub fn read_entry(package: &Path, name: &str) -> io::Result<Option<Vec<u8>>> {
    let mut file = std::fs::File::open(package)?;
    let index = read_index(&mut io::BufReader::new(&mut file))?;
    let Some(entry) = index.entry(name) else {
        return Ok(None);
    };
    if entry.len > MAX_DOCUMENT_BYTES {
        return Err(invalid(format!("{name} is {} bytes", entry.len)));
    }
    file.seek(SeekFrom::Start((index.data_start + entry.offset) as u64))?;
    let mut bytes = vec![0; entry.len];
    file.read_exact(&mut bytes)?;
    Ok(Some(bytes))
}

pub fn scene_document<T: serde::de::DeserializeOwned>(
    project: &crate::we_project::Project,
) -> io::Result<T> {
    let named = project.document.get(FILE_FIELD).and_then(serde_json::Value::as_str);
    let names: Vec<&str> = named.into_iter().chain(SCENE_DOCUMENTS).collect();
    let loose = names.iter().find_map(|name| {
        let path = project.source.join(name);
        path.is_file().then(|| std::fs::read(path))
    });
    let bytes = if let Some(bytes) = loose {
        bytes?
    } else {
        let package = project.scene_package()?;
        names
            .iter()
            .find_map(|name| read_entry(&package, name).transpose())
            .ok_or_else(|| io::Error::other("scene package has no scene document"))??
    };
    serde_json::from_slice(crate::we_project::without_bom(&bytes))
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

#[cfg(test)]
#[path = "we_package_tests.rs"]
mod tests;
