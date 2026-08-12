//! The daemon's own diagnostics log.
//!
//! The GUI launches the sidecar detached with its stdio discarded, so anything
//! the daemon prints is lost exactly when it matters most. Mirroring tracing
//! output into a size-bounded file keeps a record that survives that launch
//! mode without letting an unattended daemon fill the disk.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use console_proto::AppPaths;
use tracing_subscriber::fmt::MakeWriter;

/// Name of the active diagnostics file inside the log directory.
pub const DIAGNOSTICS_LOG_FILE: &str = "daemon.log";
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
/// Active file plus rotated generations.
const MAX_FILES: usize = 3;

/// Opens the rotating diagnostics log for tracing to write into.
///
/// The handle is cheap to clone and every clone appends to the same file.
pub fn open_diagnostics_log(paths: &AppPaths) -> io::Result<DiagnosticsLog> {
    DiagnosticsLog::open(paths.log_directory(), MAX_FILE_BYTES, MAX_FILES)
}

/// Cloneable writer handle over the shared diagnostics file.
#[derive(Clone)]
pub struct DiagnosticsLog {
    file: Arc<Mutex<RotatingFile>>,
}

impl DiagnosticsLog {
    fn open(directory: &Path, max_file_bytes: u64, max_files: usize) -> io::Result<Self> {
        let file = RotatingFile::open(directory, max_file_bytes, max_files)?;
        Ok(Self {
            file: Arc::new(Mutex::new(file)),
        })
    }
}

impl Write for DiagnosticsLog {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        lock(&self.file).write(buffer)
    }

    fn flush(&mut self) -> io::Result<()> {
        lock(&self.file).flush()
    }
}

impl<'a> MakeWriter<'a> for DiagnosticsLog {
    type Writer = Self;

    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

struct RotatingFile {
    path: PathBuf,
    /// `None` between a rotation and the next write, which reopens lazily.
    file: Option<File>,
    bytes: u64,
    max_file_bytes: u64,
    max_files: usize,
}

impl RotatingFile {
    fn open(directory: &Path, max_file_bytes: u64, max_files: usize) -> io::Result<Self> {
        fs::create_dir_all(directory)?;
        let path = directory.join(DIAGNOSTICS_LOG_FILE);
        let file = append_to(&path)?;
        let bytes = file.metadata().map(|metadata| metadata.len()).unwrap_or(0);
        Ok(Self {
            path,
            file: Some(file),
            bytes,
            max_file_bytes,
            max_files: max_files.max(1),
        })
    }

    fn rotate(&mut self) -> io::Result<()> {
        // Windows refuses to rename a file while a handle is still open.
        self.file = None;
        self.bytes = 0;
        remove_if_present(&self.generation(self.max_files - 1))?;
        for generation in (1..self.max_files.saturating_sub(1)).rev() {
            let from = self.generation(generation);
            if from.exists() {
                fs::rename(&from, self.generation(generation + 1))?;
            }
        }
        if !self.path.exists() {
            return Ok(());
        }
        if self.max_files > 1 {
            fs::rename(&self.path, self.generation(1))
        } else {
            remove_if_present(&self.path)
        }
    }

    fn generation(&self, index: usize) -> PathBuf {
        let mut name = self
            .path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| DIAGNOSTICS_LOG_FILE.to_owned());
        name.push_str(&format!(".{index}"));
        self.path.with_file_name(name)
    }
}

impl Write for RotatingFile {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        // Rotating before the record rather than after it keeps whole tracing
        // events together; a record larger than the limit still gets a file.
        let projected = self.bytes.saturating_add(buffer.len() as u64);
        if self.bytes > 0 && projected > self.max_file_bytes {
            self.rotate()?;
        }
        let written = {
            let file = match self.file.as_mut() {
                Some(file) => file,
                None => self.file.insert(append_to(&self.path)?),
            };
            file.write(buffer)?
        };
        self.bytes = self.bytes.saturating_add(written as u64);
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        match self.file.as_mut() {
            Some(file) => file.flush(),
            None => Ok(()),
        }
    }
}

fn append_to(path: &Path) -> io::Result<File> {
    OpenOptions::new().create(true).append(true).open(path)
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{super::tests::TemporaryDirectory, *};

    fn log_files(directory: &Path) -> Vec<String> {
        let mut names = fs::read_dir(directory)
            .expect("directory should be readable")
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        names.sort();
        names
    }

    #[test]
    fn writes_land_in_the_log_directory() {
        let directory = TemporaryDirectory::new();
        let mut log = DiagnosticsLog::open(&directory.0, 1024, 3).expect("log should open");

        writeln!(log, "daemon IPC server is ready").expect("write should succeed");
        log.flush().expect("flush should succeed");

        let contents = fs::read_to_string(directory.0.join(DIAGNOSTICS_LOG_FILE))
            .expect("the log file should exist");
        assert!(contents.contains("daemon IPC server is ready"));
    }

    #[test]
    fn reopening_appends_instead_of_truncating() {
        let directory = TemporaryDirectory::new();
        {
            let mut log = DiagnosticsLog::open(&directory.0, 1024, 3).expect("log should open");
            writeln!(log, "first run").expect("write should succeed");
        }

        let mut log = DiagnosticsLog::open(&directory.0, 1024, 3).expect("log should reopen");
        writeln!(log, "second run").expect("write should succeed");

        let contents = fs::read_to_string(directory.0.join(DIAGNOSTICS_LOG_FILE))
            .expect("the log file should exist");
        assert!(contents.contains("first run"), "earlier run must survive");
        assert!(contents.contains("second run"));
    }

    #[test]
    fn rotation_keeps_the_newest_generations_and_bounds_the_total() {
        let directory = TemporaryDirectory::new();
        let mut log = DiagnosticsLog::open(&directory.0, 128, 3).expect("log should open");

        // One call per record, the way the tracing writer emits events.
        for index in 0..40 {
            let record = format!("line {index} {}\n", "x".repeat(64));
            log.write_all(record.as_bytes())
                .expect("write should succeed");
        }
        log.flush().expect("flush should succeed");

        assert_eq!(
            log_files(&directory.0),
            vec!["daemon.log", "daemon.log.1", "daemon.log.2"],
            "rotation must not accumulate generations"
        );
        let active = fs::read_to_string(directory.0.join(DIAGNOSTICS_LOG_FILE))
            .expect("the active file should exist");
        assert!(active.contains("line 39"), "the newest line must be kept");
        let total = log_files(&directory.0)
            .iter()
            .map(|name| {
                fs::metadata(directory.0.join(name))
                    .expect("metadata should be readable")
                    .len()
            })
            .sum::<u64>();
        assert!(
            total < 3 * 128 + 256,
            "retained bytes should stay near the configured bound, got {total}"
        );
    }

    #[test]
    fn a_single_generation_discards_instead_of_renaming() {
        let directory = TemporaryDirectory::new();
        let mut log = DiagnosticsLog::open(&directory.0, 64, 1).expect("log should open");

        log.write_all(format!("{}\n", "a".repeat(100)).as_bytes())
            .expect("write should succeed");
        log.write_all(b"kept\n").expect("write should succeed");
        log.flush().expect("flush should succeed");

        assert_eq!(log_files(&directory.0), vec!["daemon.log"]);
        let active = fs::read_to_string(directory.0.join(DIAGNOSTICS_LOG_FILE))
            .expect("the active file should exist");
        assert_eq!(active.trim(), "kept");
    }
}
