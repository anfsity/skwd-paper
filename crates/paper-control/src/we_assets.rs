use std::io::Read;
use std::path::{Path, PathBuf};

pub const ASSETS_MISSING: &str = "Wallpaper Engine assets not found, set the WE assets directory";
const STEAMAPPS_DIR: &str = "steamapps";
const WE_ASSETS_IN_STEAMAPPS: &str = "common/wallpaper_engine/assets";
const SHADERS_DIR: &str = "shaders";
pub const HOME_STEAM_DIRS: [&str; 5] = [
    ".local/share/Steam",
    ".steam/steam",
    ".steam/debian-installation",
    ".var/app/com.valvesoftware.Steam/.local/share/Steam",
    "snap/steam/common/.local/share/Steam",
];
const LIBRARY_FOLDERS: &str = "libraryfolders.vdf";
const MAX_LIBRARY_FOLDERS_BYTES: u64 = 1024 * 1024;
const PATH_KEY: &str = "path";
const LIBRARY_DEPTH: usize = 2;
const UNTERMINATED_STRING: &str = "unterminated string";
const UNQUOTED_TEXT: &str = "unquoted text";
const MISPLACED_BRACE: &str = "brace without a key";
const UNBALANCED_BRACES: &str = "unbalanced braces";
const MISSING_VALUE: &str = "key without a value";

type Parse<T> = Result<T, &'static str>;

enum Token {
    Open,
    Close,
    Text(String),
}

fn quoted(chars: &mut std::str::Chars) -> Parse<String> {
    let mut text = String::new();
    loop {
        match chars.next().ok_or(UNTERMINATED_STRING)? {
            '"' => return Ok(text),
            '\\' => match chars.next().ok_or(UNTERMINATED_STRING)? {
                escaped @ ('\\' | '"') => text.push(escaped),
                other => text.extend(['\\', other]),
            },
            other => text.push(other),
        }
    }
}

fn tokens(text: &str) -> Parse<Vec<Token>> {
    let mut out = Vec::new();
    let mut chars = text.chars();
    while let Some(next) = chars.next() {
        match next {
            '{' => out.push(Token::Open),
            '}' => out.push(Token::Close),
            '"' => out.push(Token::Text(quoted(&mut chars)?)),
            '/' if chars.clone().next() == Some('/') => {
                chars.by_ref().find(|&skipped| skipped == '\n');
            }
            space if space.is_whitespace() => {}
            _ => return Err(UNQUOTED_TEXT),
        }
    }
    Ok(out)
}

fn library_paths(text: &str) -> Parse<Vec<PathBuf>> {
    let mut tokens = tokens(text)?.into_iter();
    let mut depth = 0usize;
    let mut paths = Vec::new();
    while let Some(token) = tokens.next() {
        match token {
            Token::Open => return Err(MISPLACED_BRACE),
            Token::Close => depth = depth.checked_sub(1).ok_or(UNBALANCED_BRACES)?,
            Token::Text(key) => match tokens.next().ok_or(MISSING_VALUE)? {
                Token::Open => depth += 1,
                Token::Text(value)
                    if depth == LIBRARY_DEPTH && key.eq_ignore_ascii_case(PATH_KEY) =>
                {
                    paths.push(PathBuf::from(value));
                }
                Token::Text(_) => {}
                Token::Close => return Err(MISSING_VALUE),
            },
        }
    }
    if depth == 0 { Ok(paths) } else { Err(UNBALANCED_BRACES) }
}

fn library_folders(steam: &Path) -> Option<String> {
    let file = std::fs::File::open(steam.join(STEAMAPPS_DIR).join(LIBRARY_FOLDERS)).ok()?;
    let mut text = String::new();
    file.take(MAX_LIBRARY_FOLDERS_BYTES + 1).read_to_string(&mut text).ok()?;
    (text.len() as u64 <= MAX_LIBRARY_FOLDERS_BYTES).then_some(text)
}

fn library_assets(library: &Path) -> PathBuf {
    library.join(STEAMAPPS_DIR).join(WE_ASSETS_IN_STEAMAPPS)
}

pub fn steamapps_of(path: &Path) -> Option<&Path> {
    path.ancestors().find(|dir| dir.file_name().is_some_and(|name| name == STEAMAPPS_DIR))
}

fn scene_library(scene: &Path) -> Option<PathBuf> {
    let scene = std::fs::canonicalize(scene).unwrap_or_else(|_| scene.to_path_buf());
    steamapps_of(&scene)?.parent().map(Path::to_path_buf)
}

#[derive(Default)]
pub struct Located {
    pub root: Option<PathBuf>,
    pub diagnosis: Option<String>,
    pub unreadable: Vec<String>,
}

fn libraries(steams: &[PathBuf], unreadable: &mut Vec<String>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for steam in steams {
        let Some(text) = library_folders(steam) else { continue };
        match library_paths(&text) {
            Ok(paths) => out.extend(paths),
            Err(err) => {
                let file = steam.join(STEAMAPPS_DIR).join(LIBRARY_FOLDERS);
                unreadable.push(format!("{} unreadable: {err}", file.display()));
            }
        }
    }
    out
}

fn candidates(
    configured: Option<&str>,
    home: Option<&Path>,
    scene: Option<&Path>,
    unreadable: &mut Vec<String>,
) -> Vec<PathBuf> {
    let steams: Vec<PathBuf> =
        home.into_iter().flat_map(|home| HOME_STEAM_DIRS.map(|steam| home.join(steam))).collect();
    let mut out: Vec<PathBuf> = configured.map(PathBuf::from).into_iter().collect();
    let found = steams.iter().cloned().chain(scene.and_then(scene_library));
    for path in found.chain(libraries(&steams, unreadable)).map(|library| library_assets(&library))
    {
        if !out.contains(&path) {
            out.push(path);
        }
    }
    out
}

pub fn locate(configured: Option<&str>, home: Option<&Path>, scene: Option<&Path>) -> Located {
    let configured = configured.filter(|text| !text.is_empty());
    if let Some(path) = configured.map(Path::new).filter(|path| path.join(SHADERS_DIR).is_dir()) {
        return Located { root: std::fs::canonicalize(path).ok(), ..Located::default() };
    }
    let mut unreadable = Vec::new();
    let candidates = candidates(configured, home, scene, &mut unreadable);
    let found = candidates.iter().find(|path| path.join(SHADERS_DIR).is_dir());
    let diagnosis = match (found, configured) {
        (None, _) => Some(format!("{ASSETS_MISSING} (tried {candidates:?})")),
        (Some(_), Some(path)) => {
            Some(format!("configured WE assets {path} have no {SHADERS_DIR} directory"))
        }
        (Some(_), None) => None,
    };
    Located { root: found.and_then(|path| std::fs::canonicalize(path).ok()), diagnosis, unreadable }
}

#[cfg(test)]
#[path = "we_assets_tests.rs"]
mod tests;
