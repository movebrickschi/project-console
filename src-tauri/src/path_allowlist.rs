//! Session-scoped allowlist for local paths the WebView may touch.
//!
//! Approval originates only from Rust-side native dialogs or from paths the
//! host itself created (cache files, joined save destinations). The WebView
//! cannot register an arbitrary path.

use std::{
    collections::{HashMap, HashSet},
    path::{Component, Path, PathBuf},
    sync::{Mutex, OnceLock},
};

use serde::Serialize;

/// One opaque editor / program entry returned to the WebView.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalProgramRef {
    pub id: String,
    pub name: String,
}

#[derive(Default)]
struct PathAllowlist {
    /// Exact files the operator (or Rust) approved for this session.
    files: HashSet<PathBuf>,
    /// Directory prefixes: any path under these is allowed.
    dirs: HashSet<PathBuf>,
    /// Opaque id to absolute executable path for `open_local_path`.
    programs: HashMap<String, PathBuf>,
}

fn store() -> &'static Mutex<PathAllowlist> {
    static STORE: OnceLock<Mutex<PathAllowlist>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(PathAllowlist::default()))
}

/// Rejects raw inputs that still carry `..` before normalization.
fn rejects_traversal(path: &Path) -> bool {
    path.components()
        .any(|component| matches!(component, Component::ParentDir))
}

/// Strips Windows verbatim (`\\?\`) prefixes so comparisons stay consistent.
fn strip_verbatim(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    #[cfg(windows)]
    {
        if let Some(rest) = text.strip_prefix(r"\\?\") {
            if let Some(unc) = rest.strip_prefix(r"UNC\") {
                return PathBuf::from(format!(r"\\{unc}"));
            }
            return PathBuf::from(rest);
        }
    }
    let _ = &text;
    path
}

/// Canonicalizes an existing path, or parent+name for a not-yet-created file.
pub fn normalize_path(path: &Path) -> Result<PathBuf, String> {
    if rejects_traversal(path) {
        return Err("path must not contain '..'".to_owned());
    }
    if path.as_os_str().is_empty() {
        return Err("path must not be empty".to_owned());
    }
    if path.exists() {
        let canonical = path
            .canonicalize()
            .map_err(|error| format!("cannot resolve path: {error}"))?;
        return Ok(strip_verbatim(canonical));
    }
    let parent = path
        .parent()
        .filter(|value| !value.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if !parent.exists() {
        return Err("parent directory does not exist".to_owned());
    }
    let parent = parent
        .canonicalize()
        .map_err(|error| format!("cannot resolve parent directory: {error}"))?;
    let name = path
        .file_name()
        .ok_or_else(|| "path has no file name".to_owned())?;
    Ok(strip_verbatim(parent).join(name))
}

fn paths_equal(left: &Path, right: &Path) -> bool {
    #[cfg(windows)]
    {
        left.to_string_lossy()
            .eq_ignore_ascii_case(&right.to_string_lossy())
    }
    #[cfg(not(windows))]
    {
        left == right
    }
}

fn is_under_dir(path: &Path, dir: &Path) -> bool {
    #[cfg(windows)]
    {
        let path_text = path.to_string_lossy().to_ascii_lowercase().replace('/', "\\");
        let mut dir_text = dir.to_string_lossy().to_ascii_lowercase().replace('/', "\\");
        if path_text == dir_text {
            return true;
        }
        if !dir_text.ends_with('\\') {
            dir_text.push('\\');
        }
        path_text.starts_with(&dir_text)
    }
    #[cfg(not(windows))]
    {
        path.starts_with(dir)
    }
}

/// Registers an exact file path (dialog pick, cache file, joined save path).
pub fn approve_file(path: &Path) -> Result<String, String> {
    let normalized = normalize_path(path)?;
    let display = normalized.to_string_lossy().into_owned();
    store()
        .lock()
        .map_err(|_| "path allowlist lock poisoned".to_owned())?
        .files
        .insert(normalized);
    Ok(display)
}

/// Registers a directory prefix (dialog folder pick).
pub fn approve_dir(path: &Path) -> Result<String, String> {
    let normalized = normalize_path(path)?;
    if normalized.exists() && !normalized.is_dir() {
        return Err("approved path is not a directory".to_owned());
    }
    let display = normalized.to_string_lossy().into_owned();
    store()
        .lock()
        .map_err(|_| "path allowlist lock poisoned".to_owned())?
        .dirs
        .insert(normalized);
    Ok(display)
}

/// True when `path` is an approved file or lives under an approved directory.
pub fn is_path_allowed(path: &Path) -> bool {
    let Ok(normalized) = normalize_path(path) else {
        return false;
    };
    let Ok(guard) = store().lock() else {
        return false;
    };
    if guard
        .files
        .iter()
        .any(|item| paths_equal(item, &normalized))
    {
        return true;
    }
    guard.dirs.iter().any(|dir| is_under_dir(&normalized, dir))
}

/// Ensures `path` is allowlisted; returns the normalized path.
pub fn require_allowed(path: &Path) -> Result<PathBuf, String> {
    let normalized = normalize_path(path)?;
    if !is_path_allowed(&normalized) {
        return Err("local path is not approved for this session".to_owned());
    }
    Ok(normalized)
}

/// Stores an executable chosen via the native dialog; returns an opaque ref.
pub fn register_program(path: &Path) -> Result<LocalProgramRef, String> {
    let normalized = normalize_path(path)?;
    if !normalized.is_file() {
        return Err("selected program is not a file".to_owned());
    }
    let name = normalized
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("program")
        .to_owned();
    let id = format!(
        "prog-{:x}-{:x}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0)
    );
    store()
        .lock()
        .map_err(|_| "path allowlist lock poisoned".to_owned())?
        .programs
        .insert(id.clone(), normalized);
    Ok(LocalProgramRef { id, name })
}

/// Resolves a previously registered program id to its absolute path.
pub fn resolve_program(id: &str) -> Result<PathBuf, String> {
    let trimmed = id.trim();
    if trimmed.is_empty() {
        return Err("program id must not be empty".to_owned());
    }
    store()
        .lock()
        .map_err(|_| "path allowlist lock poisoned".to_owned())?
        .programs
        .get(trimmed)
        .cloned()
        .ok_or_else(|| "unknown program id".to_owned())
}

/// Returns the subset of `ids` that are still registered in this session.
pub fn filter_known_program_ids(ids: &[String]) -> Vec<String> {
    let Ok(guard) = store().lock() else {
        return Vec::new();
    };
    ids.iter()
        .filter(|id| guard.programs.contains_key(id.trim()))
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{approve_dir, approve_file, is_path_allowed, normalize_path};
    use std::fs;
    use std::path::Path;

    #[test]
    fn rejects_parent_dir_components() {
        assert!(normalize_path(Path::new("foo/../bar")).is_err());
    }

    #[test]
    fn directory_prefix_allows_children() {
        let root = std::env::temp_dir().join(format!("pc-allow-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("temp dir");
        let child = root.join("notes.txt");
        fs::write(&child, b"a").expect("seed");
        approve_dir(&root).expect("approve dir");
        assert!(is_path_allowed(&child));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn exact_file_approval_does_not_widen_to_siblings() {
        let root = std::env::temp_dir().join(format!("pc-allow-file-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("temp dir");
        let allowed = root.join("a.txt");
        let other = root.join("b.txt");
        fs::write(&allowed, b"a").expect("seed a");
        fs::write(&other, b"b").expect("seed b");
        approve_file(&allowed).expect("approve file");
        assert!(is_path_allowed(&allowed));
        assert!(!is_path_allowed(&other));
        let _ = fs::remove_dir_all(&root);
    }
}
