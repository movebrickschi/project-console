//! Detached daemon sidecar launch.
//!
//! The daemon must outlive the GUI process, so it is started in its own process
//! group with no inherited console or standard streams and is never killed by
//! this crate.

use std::{
    io,
    path::Path,
    process::{Command, Stdio},
};

use crate::ClientError;

#[cfg(windows)]
const DETACHED_PROCESS: u32 = 0x0000_0008;
#[cfg(windows)]
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
/// Leaves the job object the GUI may belong to, so tearing that job down cannot
/// terminate the daemon. Not every job permits breakaway, hence the fallback.
#[cfg(windows)]
const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;

/// Starts the daemon binary detached and returns its process id.
///
/// The data directory is passed explicitly so the sidecar can never resolve a
/// different location than the client that started it.
pub(crate) fn spawn_daemon(program: &Path, data_directory: &Path) -> Result<u32, ClientError> {
    #[cfg(windows)]
    {
        match spawn_windows(
            program,
            data_directory,
            DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_BREAKAWAY_FROM_JOB,
        ) {
            Ok(pid) => Ok(pid),
            // A job that forbids breakaway still allows a detached child.
            Err(_) => spawn_windows(
                program,
                data_directory,
                DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP,
            )
            .map_err(|error| launch_error(program, error)),
        }
    }

    #[cfg(not(windows))]
    {
        spawn_detached(program, data_directory).map_err(|error| launch_error(program, error))
    }
}

fn base_command(program: &Path, data_directory: &Path) -> Command {
    let mut command = Command::new(program);
    command
        .env("PROJECT_CONSOLE_DATA_DIR", data_directory)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

fn launch_error(program: &Path, error: io::Error) -> ClientError {
    ClientError::Launch(format!("{}: {error}", program.display()))
}

#[cfg(windows)]
fn spawn_windows(program: &Path, data_directory: &Path, flags: u32) -> io::Result<u32> {
    use std::os::windows::process::CommandExt;

    let mut command = base_command(program, data_directory);
    command.creation_flags(flags);
    // `std::process::Child` does not kill on drop, so the daemon keeps running.
    Ok(command.spawn()?.id())
}

#[cfg(not(windows))]
fn spawn_detached(program: &Path, data_directory: &Path) -> io::Result<u32> {
    let mut command = base_command(program, data_directory);

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // A new process group survives terminal signals sent to the GUI.
        command.process_group(0);
    }

    let mut child = command.spawn()?;
    let pid = child.id();
    // The daemon stays a child of this process, and a child that is never
    // waited on becomes a zombie the moment it exits. Dropping the handle does
    // not reap it, so a thread sits on the wait; it costs nothing until the
    // daemon stops, and there is at most one of these per launch attempt.
    std::thread::Builder::new()
        .name("daemon-reaper".to_owned())
        .spawn(move || {
            let _ = child.wait();
        })?;
    Ok(pid)
}
