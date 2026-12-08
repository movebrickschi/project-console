//! Session-scoped allowlist for local filesystem paths used by SFTP transfers.
//!
//! The desktop host pushes dialog-approved paths via `system.grantLocalPaths`.
//! Transfer RPCs refuse any local path that is not an exact approved file or
//! under an approved directory prefix. Semantics mirror the Tauri
//! `path_allowlist` module so both gates agree.

use std::{
    collections::HashSet,
    path::{Component, Path, PathBuf},
    sync::Mutex,
};

#[derive(Default)]
struct State {
    files: HashSet<PathBuf>,
    dirs: HashSet<PathBuf>,
    /// Exact files approved as an overwrite target (a download destination).
    writable: HashSet<PathBuf>,
}

/// Process-wide store of host-granted local paths for SFTP I/O.
#[derive(Default)]
pub(crate) struct LocalPathAllowlist {
    state: Mutex<State>,
}

impl LocalPathAllowlist {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Registers exact files and directory prefixes; returns normalized forms.
    pub(crate) fn grant(
        &self,
        files: &[String],
        dirs: &[String],
    ) -> Result<(Vec<String>, Vec<String>), String> {
        let mut granted_files = Vec::with_capacity(files.len());
        let mut granted_dirs = Vec::with_capacity(dirs.len());
        let mut guard = self
            .state
            .lock()
            .map_err(|_| "local path allowlist lock poisoned".to_owned())?;

        for raw in files {
            let normalized = normalize_path(Path::new(raw))?;
            let display = normalized.to_string_lossy().into_owned();
            guard.files.insert(normalized);
            granted_files.push(display);
        }
        for raw in dirs {
            let normalized = normalize_path(Path::new(raw))?;
            if normalized.exists() && !normalized.is_dir() {
                return Err(format!("approved path is not a directory: {raw}"));
            }
            let display = normalized.to_string_lossy().into_owned();
            guard.dirs.insert(normalized);
            granted_dirs.push(display);
        }
        Ok((granted_files, granted_dirs))
    }

    /// Registers exact files as write targets; they become readable too.
    pub(crate) fn grant_writable(&self, files: &[String]) -> Result<(), String> {
        let mut guard = self
            .state
            .lock()
            .map_err(|_| "local path allowlist lock poisoned".to_owned())?;
        for raw in files {
            let normalized = normalize_path(Path::new(raw))?;
            guard.files.insert(normalized.clone());
            guard.writable.insert(normalized);
        }
        Ok(())
    }

    /// Ensures `path` was granted as a write target; a read grant is not enough.
    pub(crate) fn require_writable(&self, path: &Path) -> Result<PathBuf, String> {
        let normalized = normalize_path(path)?;
        let guard = self
            .state
            .lock()
            .map_err(|_| "local path allowlist lock poisoned".to_owned())?;
        if guard
            .writable
            .iter()
            .any(|item| paths_equal(item, &normalized))
        {
            Ok(normalized)
        } else {
            Err("local path is not approved as a download target".to_owned())
        }
    }

    /// True when `path` is an approved file or lives under an approved directory.
    pub(crate) fn is_allowed(&self, path: &Path) -> bool {
        let Ok(normalized) = normalize_path(path) else {
            return false;
        };
        let Ok(guard) = self.state.lock() else {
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
    pub(crate) fn require_allowed(&self, path: &Path) -> Result<PathBuf, String> {
        let normalized = normalize_path(path)?;
        if !self.is_allowed(&normalized) {
            return Err("local path is not approved for transfer".to_owned());
        }
        Ok(normalized)
    }
}

fn rejects_traversal(path: &Path) -> bool {
    path.components()
        .any(|component| matches!(component, Component::ParentDir))
}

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
pub(crate) fn normalize_path(path: &Path) -> Result<PathBuf, String> {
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
        let path_text = path
            .to_string_lossy()
            .to_ascii_lowercase()
            .replace('/', "\\");
        let mut dir_text = dir
            .to_string_lossy()
            .to_ascii_lowercase()
            .replace('/', "\\");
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

#[cfg(test)]
mod tests {
    use super::{LocalPathAllowlist, normalize_path};
    use std::fs;
    use std::path::Path;

    #[test]
    fn rejects_parent_dir_components() {
        assert!(normalize_path(Path::new("foo/../bar")).is_err());
    }

    #[test]
    fn ungranted_path_is_rejected() {
        let allowlist = LocalPathAllowlist::new();
        let root = std::env::temp_dir().join(format!("pc-daemon-deny-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("temp dir");
        let file = root.join("secret.txt");
        fs::write(&file, b"x").expect("seed");
        assert!(!allowlist.is_allowed(&file));
        assert!(allowlist.require_allowed(&file).is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn exact_file_grant_allows_only_that_file() {
        let allowlist = LocalPathAllowlist::new();
        let root = std::env::temp_dir().join(format!("pc-daemon-file-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("temp dir");
        let allowed = root.join("a.txt");
        let other = root.join("b.txt");
        fs::write(&allowed, b"a").expect("seed a");
        fs::write(&other, b"b").expect("seed b");
        allowlist
            .grant(&[allowed.to_string_lossy().into_owned()], &[])
            .expect("grant");
        assert!(allowlist.is_allowed(&allowed));
        assert!(!allowlist.is_allowed(&other));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn directory_prefix_allows_children() {
        let allowlist = LocalPathAllowlist::new();
        let root = std::env::temp_dir().join(format!("pc-daemon-dir-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("temp dir");
        let child = root.join("notes.txt");
        fs::write(&child, b"a").expect("seed");
        allowlist
            .grant(&[], &[root.to_string_lossy().into_owned()])
            .expect("grant dir");
        assert!(allowlist.is_allowed(&child));
        assert!(allowlist.is_allowed(&root));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_read_grant_does_not_make_a_file_writable() {
        let allowlist = LocalPathAllowlist::new();
        let root = std::env::temp_dir().join(format!("pc-daemon-write-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("temp dir");
        let inside = root.join("existing.txt");
        fs::write(&inside, b"keep").expect("seed");
        allowlist
            .grant(&[], &[root.to_string_lossy().into_owned()])
            .expect("grant dir");
        assert!(allowlist.is_allowed(&inside));
        assert!(allowlist.require_writable(&inside).is_err());
        let target = root.join("download.bin");
        allowlist
            .grant_writable(&[target.to_string_lossy().into_owned()])
            .expect("grant writable");
        assert!(allowlist.require_writable(&target).is_ok());
        assert!(allowlist.is_allowed(&target));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn grant_returns_normalized_paths() {
        let allowlist = LocalPathAllowlist::new();
        let root = std::env::temp_dir().join(format!("pc-daemon-norm-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("temp dir");
        let file = root.join("c.txt");
        fs::write(&file, b"c").expect("seed");
        let (files, dirs) = allowlist
            .grant(
                &[file.to_string_lossy().into_owned()],
                &[root.to_string_lossy().into_owned()],
            )
            .expect("grant");
        assert_eq!(files.len(), 1);
        assert_eq!(dirs.len(), 1);
        assert!(allowlist.is_allowed(Path::new(&files[0])));
        let _ = fs::remove_dir_all(&root);
    }
}
