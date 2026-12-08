//! Local disk I/O for ZMODEM transfers and related desktop file helpers.
//!
//! Paths reach these commands only after a Rust-side native dialog (or another
//! trusted Rust flow such as `prepare_open_cache_path`) has registered them in
//! the session allowlist. The WebView still has no general filesystem plugin.

use std::{
    fs::{self, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::Serialize;
use tauri::{AppHandle, Runtime};
use tauri_plugin_dialog::{DialogExt, FilePath};

use crate::path_allowlist::{self, LocalProgramRef};

/// Largest single chunk the WebView may ask to read or append.
const MAX_CHUNK_BYTES: u32 = 256 * 1024;
/// Hard cap so a runaway `sz` cannot fill the disk unnoticed.
const MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;

fn file_path_to_pathbuf(file: FilePath) -> Result<PathBuf, String> {
    file.into_path()
        .map_err(|error| format!("invalid dialog path: {error}"))
}

/// Native multi-file picker; selected paths are allowlisted for this session.
#[tauri::command]
pub async fn pick_local_files<R: Runtime>(
    app: AppHandle<R>,
    title: Option<String>,
) -> Result<Option<Vec<String>>, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let mut builder = app.dialog().file();
    if let Some(title) = title {
        builder = builder.set_title(title);
    }
    builder.pick_files(move |files| {
        let _ = tx.send(files);
    });
    match rx.await {
        Ok(Some(files)) => {
            let mut approved = Vec::with_capacity(files.len());
            for file in files {
                let path = file_path_to_pathbuf(file)?;
                approved.push(path_allowlist::approve_file(&path)?);
            }
            Ok(Some(approved))
        }
        Ok(None) => Ok(None),
        Err(_) => Err("file dialog closed unexpectedly".to_owned()),
    }
}

/// Native directory picker; the folder is registered as an allowed prefix.
#[tauri::command]
pub async fn pick_local_directory<R: Runtime>(
    app: AppHandle<R>,
    title: Option<String>,
    default_path: Option<String>,
) -> Result<Option<String>, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let mut builder = app.dialog().file();
    if let Some(title) = title {
        builder = builder.set_title(title);
    }
    if let Some(default_path) = default_path.filter(|value| !value.is_empty()) {
        builder = builder.set_directory(default_path);
    }
    builder.pick_folder(move |folder| {
        let _ = tx.send(folder);
    });
    match rx.await {
        Ok(Some(folder)) => {
            let path = file_path_to_pathbuf(folder)?;
            Ok(Some(path_allowlist::approve_dir(&path)?))
        }
        Ok(None) => Ok(None),
        Err(_) => Err("directory dialog closed unexpectedly".to_owned()),
    }
}

/// Native save-file picker; the chosen destination is allowlisted.
#[tauri::command]
pub async fn pick_save_file<R: Runtime>(
    app: AppHandle<R>,
    title: Option<String>,
    default_path: Option<String>,
) -> Result<Option<String>, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let mut builder = app.dialog().file();
    if let Some(title) = title {
        builder = builder.set_title(title);
    }
    if let Some(default_path) = default_path.filter(|value| !value.is_empty()) {
        let as_path = PathBuf::from(&default_path);
        if let Some(parent) = as_path
            .parent()
            .filter(|value| !value.as_os_str().is_empty())
        {
            builder = builder.set_directory(parent);
        }
        if let Some(name) = as_path.file_name().and_then(|value| value.to_str()) {
            builder = builder.set_file_name(name);
        }
    }
    builder.save_file(move |file| {
        let _ = tx.send(file);
    });
    match rx.await {
        Ok(Some(file)) => {
            let path = file_path_to_pathbuf(file)?;
            // The operator chose this exact file to be (over)written.
            Ok(Some(path_allowlist::approve_writable_file(&path)?))
        }
        Ok(None) => Ok(None),
        Err(_) => Err("save dialog closed unexpectedly".to_owned()),
    }
}

/// Native executable picker; returns an opaque program id, never a raw path.
#[tauri::command]
pub async fn pick_local_program<R: Runtime>(
    app: AppHandle<R>,
    default_path: Option<String>,
) -> Result<Option<LocalProgramRef>, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let mut builder = app.dialog().file();
    if let Some(default_path) = default_path.filter(|value| !value.is_empty()) {
        let as_path = PathBuf::from(&default_path);
        if let Some(parent) = as_path
            .parent()
            .filter(|value| !value.as_os_str().is_empty())
        {
            builder = builder.set_directory(parent);
        }
    }
    builder.pick_file(move |file| {
        let _ = tx.send(file);
    });
    match rx.await {
        Ok(Some(file)) => {
            let path = file_path_to_pathbuf(file)?;
            Ok(Some(path_allowlist::register_program(&path)?))
        }
        Ok(None) => Ok(None),
        Err(_) => Err("program dialog closed unexpectedly".to_owned()),
    }
}

/// Native image picker used for the terminal backdrop; path is allowlisted.
#[tauri::command]
pub async fn pick_local_image<R: Runtime>(
    app: AppHandle<R>,
    title: Option<String>,
) -> Result<Option<String>, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let mut builder = app
        .dialog()
        .file()
        .add_filter("Images", &["png", "jpg", "jpeg", "webp", "gif"]);
    if let Some(title) = title {
        builder = builder.set_title(title);
    }
    builder.pick_file(move |file| {
        let _ = tx.send(file);
    });
    match rx.await {
        Ok(Some(file)) => {
            let path = file_path_to_pathbuf(file)?;
            Ok(Some(path_allowlist::approve_file(&path)?))
        }
        Ok(None) => Ok(None),
        Err(_) => Err("image dialog closed unexpectedly".to_owned()),
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalFileStat {
    path: String,
    name: String,
    size: u64,
}

/// Size and base name of a user-picked file we are about to send.
#[tauri::command]
pub fn stat_local_file(path: String) -> Result<LocalFileStat, String> {
    let path = path_allowlist::require_allowed(Path::new(&path))?;
    let metadata = fs::metadata(&path).map_err(|error| format!("无法读取文件：{error}"))?;
    if !metadata.is_file() {
        return Err("所选路径不是文件".to_owned());
    }
    if metadata.len() > MAX_FILE_BYTES {
        return Err("文件超过 512 MiB，请改用文件管理传输".to_owned());
    }
    let name = path
        .file_name()
        .and_then(|value| value.to_str())
        .filter(|value| !value.is_empty())
        .unwrap_or("download")
        .to_owned();
    Ok(LocalFileStat {
        path: path.to_string_lossy().into_owned(),
        name,
        size: metadata.len(),
    })
}

/// Reads one slice of a local file as standard base64.
#[tauri::command]
pub fn read_local_file_chunk(path: String, offset: u64, length: u32) -> Result<String, String> {
    if length == 0 || length > MAX_CHUNK_BYTES {
        return Err("无效的读取长度".to_owned());
    }
    let path = path_allowlist::require_allowed(Path::new(&path))?;
    let mut file = fs::File::open(&path).map_err(|error| format!("无法打开文件：{error}"))?;
    let size = file
        .metadata()
        .map_err(|error| format!("无法读取文件：{error}"))?
        .len();
    if offset > size {
        return Err("读取偏移超出文件末尾".to_owned());
    }
    file.seek(SeekFrom::Start(offset))
        .map_err(|error| format!("无法定位文件：{error}"))?;
    let take = (length as u64).min(size - offset) as usize;
    let mut buffer = vec![0_u8; take];
    let read = file
        .read(&mut buffer)
        .map_err(|error| format!("读取文件失败：{error}"))?;
    buffer.truncate(read);
    Ok(STANDARD.encode(buffer))
}

/// Creates or truncates the destination of an incoming transfer.
#[tauri::command]
pub fn create_local_file(path: String) -> Result<(), String> {
    let path = path_allowlist::require_writable_file(Path::new(&path))?;
    if path
        .parent()
        .is_some_and(|parent| !parent.as_os_str().is_empty() && !parent.is_dir())
    {
        return Err("保存目录不存在".to_owned());
    }
    OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&path)
        .map_err(|error| format!("无法创建文件：{error}"))?;
    Ok(())
}

/// Appends one chunk to a file created for an incoming transfer.
#[tauri::command]
pub fn append_local_file(path: String, data_base64: String) -> Result<(), String> {
    let path = path_allowlist::require_writable_file(Path::new(&path))?;
    let bytes = STANDARD
        .decode(data_base64)
        .map_err(|_| "文件内容不是有效的 Base64".to_owned())?;
    if bytes.len() > MAX_CHUNK_BYTES as usize {
        return Err("写入块过大".to_owned());
    }
    // Only append to an already-created, allowlisted file — never create anew.
    let mut file = OpenOptions::new()
        .create(false)
        .append(true)
        .open(&path)
        .map_err(|error| format!("无法写入文件：{error}"))?;
    let next = file
        .metadata()
        .map_err(|error| format!("无法读取文件：{error}"))?
        .len()
        + bytes.len() as u64;
    if next > MAX_FILE_BYTES {
        return Err("文件超过 512 MiB，已中止写入".to_owned());
    }
    file.write_all(&bytes)
        .map_err(|error| format!("写入文件失败：{error}"))?;
    Ok(())
}

/// Folder name under the OS temp directory for `open_local_path` downloads.
const OPEN_CACHE_DIR_NAME: &str = "project-console-open";

fn open_cache_root() -> PathBuf {
    std::env::temp_dir().join(OPEN_CACHE_DIR_NAME)
}

/// Sweeps leftover `project-console-open` session folders.
///
/// Called once from GUI setup so the cache cannot grow without bound across
/// launches. In-use files (still open in an editor) are skipped by ignoring
/// removal errors. Only startup cleanup is performed; a successful
/// `open_local_path` leaves its file until the next launch so the operator can
/// keep editing.
pub fn cleanup_open_cache() {
    let root = open_cache_root();
    let Ok(entries) = fs::read_dir(&root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let _ = fs::remove_dir_all(&path);
        } else {
            let _ = fs::remove_file(&path);
        }
    }
}

/// A unique cache path under the OS temp directory for opening a remote file.
#[tauri::command]
pub fn prepare_open_cache_path(file_name: String) -> Result<String, String> {
    let root = open_cache_root();
    let folder = root.join(format!("{}", uuid_like()));
    fs::create_dir_all(&folder).map_err(|error| format!("无法创建临时目录：{error}"))?;
    let _ = path_allowlist::approve_dir(&folder)?;
    let safe = sanitize_file_name(&file_name);
    let destination = folder.join(safe);
    path_allowlist::approve_writable_file(&destination)
}

/// Opens a previously downloaded local file with the system default app, or
/// with a previously picked program identified by `program_id`.
#[tauri::command]
pub fn open_local_path(path: String, program_id: Option<String>) -> Result<(), String> {
    // Only files this host downloaded for opening; a read approval (say, a
    // picked folder) must not turn into launching whatever sits in it.
    let path = path_allowlist::require_writable_file(Path::new(&path))?;
    if !path.is_file() {
        return Err("要打开的本地文件不存在".to_owned());
    }
    match program_id {
        Some(id) if !id.trim().is_empty() => {
            let program = path_allowlist::resolve_program(&id)?;
            std::process::Command::new(&program)
                .arg(&path)
                .spawn()
                .map_err(|error| format!("无法启动编辑器：{error}"))?;
            Ok(())
        }
        _ => tauri_plugin_opener::open_path(path.to_string_lossy().into_owned(), None::<&str>)
            .map_err(|error| format!("无法打开文件：{error}")),
    }
}

fn uuid_like() -> String {
    format!(
        "{:x}-{:x}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0)
    )
}

/// Joins a picked directory and a sanitized name, uniquifying collisions.
#[tauri::command]
pub fn join_save_path(directory: String, file_name: String) -> Result<String, String> {
    let directory = path_allowlist::require_allowed(Path::new(&directory))?;
    if !directory.is_dir() {
        return Err("保存位置不是目录".to_owned());
    }
    let safe = sanitize_file_name(&file_name);
    let destination = unique_path(&directory, &safe);
    path_allowlist::approve_writable_file(&destination)
}

fn is_reserved_windows_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name);
    matches!(
        stem.to_ascii_lowercase().as_str(),
        "con"
            | "prn"
            | "aux"
            | "nul"
            | "com1"
            | "com2"
            | "com3"
            | "com4"
            | "com5"
            | "com6"
            | "com7"
            | "com8"
            | "com9"
            | "lpt1"
            | "lpt2"
            | "lpt3"
            | "lpt4"
            | "lpt5"
            | "lpt6"
            | "lpt7"
            | "lpt8"
            | "lpt9"
    )
}

pub(crate) fn sanitize_file_name(name: &str) -> String {
    let base = Path::new(name.trim())
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("");
    let mut cleaned = String::new();
    for ch in base.chars() {
        if ch.is_control() || "<>:\"/\\|?*".contains(ch) {
            cleaned.push('_');
        } else {
            cleaned.push(ch);
        }
    }
    let cleaned = cleaned.trim_end_matches([' ', '.']);
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." || is_reserved_windows_name(cleaned)
    {
        "download".to_owned()
    } else {
        cleaned.to_owned()
    }
}

fn unique_path(directory: &Path, file_name: &str) -> PathBuf {
    let candidate = directory.join(file_name);
    if !candidate.exists() {
        return candidate;
    }
    let path = Path::new(file_name);
    let stem = path
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("download");
    let ext = path.extension().and_then(|value| value.to_str());
    for index in 1..10_000 {
        let next = match ext {
            Some(ext) => format!("{stem} ({index}).{ext}"),
            None => format!("{stem} ({index})"),
        };
        let candidate = directory.join(next);
        if !candidate.exists() {
            return candidate;
        }
    }
    directory.join(format!("{stem}-{}", std::process::id()))
}

/// Deletes an allowlisted local file. Used to discard partial ZMODEM downloads.
#[tauri::command]
pub fn remove_local_file(path: String) -> Result<(), String> {
    let path = path_allowlist::require_writable_file(Path::new(&path))?;
    if path.is_dir() {
        return Err("refusing to remove a directory".to_owned());
    }
    if path.exists() {
        fs::remove_file(&path).map_err(|error| format!("cannot remove file: {error}"))?;
    }
    Ok(())
}

/// Returns program ids that are still registered in this desktop session.
#[tauri::command]
pub fn filter_known_program_ids(program_ids: Vec<String>) -> Result<Vec<String>, String> {
    Ok(path_allowlist::filter_known_program_ids(&program_ids))
}

#[cfg(test)]
mod tests {
    use super::{sanitize_file_name, unique_path};
    use std::fs;

    #[test]
    fn strips_directory_components_and_unsafe_characters() {
        assert_eq!(sanitize_file_name("/etc/passwd"), "passwd");
        assert_eq!(sanitize_file_name("a<b>.log"), "a_b_.log");
        assert_eq!(sanitize_file_name("CON"), "download");
        assert_eq!(sanitize_file_name("com1.txt"), "download");
        assert_eq!(sanitize_file_name("..."), "download");
    }

    #[test]
    fn uniquifies_an_existing_name() {
        let root = std::env::temp_dir().join(format!("pc-zmodem-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("temp dir");
        fs::write(root.join("notes.txt"), b"a").expect("seed");
        let first = unique_path(&root, "notes.txt");
        assert_eq!(
            first.file_name().and_then(|n| n.to_str()),
            Some("notes (1).txt")
        );
        let _ = fs::remove_dir_all(&root);
    }
}
