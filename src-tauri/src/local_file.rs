//! Local disk I/O for ZMODEM transfers.
//!
//! Paths come from the native file/directory pickers. The WebView still has
//! no general filesystem plugin; these commands only exist so a user-chosen
//! file can be read or written without pulling the whole transfer through a
//! daemon RPC frame.

use std::{
    fs::{self, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::Serialize;

/// Largest single chunk the WebView may ask to read or append.
const MAX_CHUNK_BYTES: u32 = 256 * 1024;
/// Hard cap so a runaway `sz` cannot fill the disk unnoticed.
const MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;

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
    let path = PathBuf::from(&path);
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
    let path = Path::new(&path);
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
        .open(path)
        .map_err(|error| format!("无法创建文件：{error}"))?;
    Ok(())
}

/// Appends one chunk to a file created for an incoming transfer.
#[tauri::command]
pub fn append_local_file(path: String, data_base64: String) -> Result<(), String> {
    let bytes = STANDARD
        .decode(data_base64)
        .map_err(|_| "文件内容不是有效的 Base64".to_owned())?;
    if bytes.len() > MAX_CHUNK_BYTES as usize {
        return Err("写入块过大".to_owned());
    }
    let mut file = OpenOptions::new()
        .create(true)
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

/// A unique cache path under the OS temp directory for opening a remote file.
#[tauri::command]
pub fn prepare_open_cache_path(file_name: String) -> Result<String, String> {
    let root = std::env::temp_dir().join("project-console-open");
    let folder = root.join(format!("{}", uuid_like()));
    fs::create_dir_all(&folder).map_err(|error| format!("无法创建临时目录：{error}"))?;
    let safe = sanitize_file_name(&file_name);
    Ok(folder.join(safe).to_string_lossy().into_owned())
}

/// Opens a previously downloaded local file with the system default app, or
/// with `with` when the operator picked a specific program.
#[tauri::command]
pub fn open_local_path(path: String, with: Option<String>) -> Result<(), String> {
    let path = PathBuf::from(&path);
    if !path.is_file() {
        return Err("要打开的本地文件不存在".to_owned());
    }
    match with {
        Some(program) if !program.trim().is_empty() => {
            std::process::Command::new(program.trim())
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
    let directory = PathBuf::from(&directory);
    if !directory.is_dir() {
        return Err("保存位置不是目录".to_owned());
    }
    let safe = sanitize_file_name(&file_name);
    let destination = unique_path(&directory, &safe);
    Ok(destination.to_string_lossy().into_owned())
}

fn is_reserved_windows_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name);
    matches!(
        stem.to_ascii_lowercase().as_str(),
        "con" | "prn" | "aux" | "nul" | "com1" | "com2" | "com3" | "com4" | "com5" | "com6"
            | "com7" | "com8" | "com9" | "lpt1" | "lpt2" | "lpt3" | "lpt4" | "lpt5" | "lpt6"
            | "lpt7" | "lpt8" | "lpt9"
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
        assert_eq!(first.file_name().and_then(|n| n.to_str()), Some("notes (1).txt"));
        let _ = fs::remove_dir_all(&root);
    }
}
