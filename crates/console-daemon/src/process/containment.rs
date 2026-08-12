//! Making a managed process die with the daemon that started it.
//!
//! A daemon that disappears without stopping its services leaves them running
//! with nothing owning them: the console can no longer see or stop them, the
//! next start marks their runs failed, and their ports stay busy so starting
//! them again fails too. The only way to avoid that is a guarantee the kernel
//! enforces, because a daemon that is killed outright runs none of its own
//! cleanup.
//!
//! On Windows that guarantee is a Job Object created with kill-on-close: when
//! the last handle to the job goes away — including because the process holding
//! it was terminated — every process in the job is terminated too. Membership
//! is inherited, so a whole tree is covered by claiming its root.
//!
//! `process_wrap`'s job wrapper looks like it already does this. It does not:
//! it decides whether to set the limit by asking the command wrap whether
//! `KillOnDrop` was applied, but `spawn()` moves the wrapper registry out of
//! the wrap before running that hook, so the answer is always "no" and the
//! limit is never set (process-wrap 8.2.1, and still the case upstream). Its
//! job is still what terminates a tree on request, so this one is layered on
//! top rather than replacing it — and it has to be one job per process, since
//! Windows refuses to nest a job that already has a different parent.
//!
//! Only what is inside the job when the daemon dies is covered, so *when* the
//! claim happens decides how much of the tree it protects. `JobObject` starts
//! the process suspended and resumes it while wrapping the child, and
//! process-wrap runs every `post_spawn` hook before any child wrapping. A claim
//! made from there therefore lands while the process still cannot have started
//! anything; one made after `spawn()` returns races the process's own first
//! children, and whichever of them wins that race stays outside the job and
//! outlives the daemon — for a command whose root is a shell or a launcher,
//! that escapee is the server holding the port.

use process_wrap::tokio::TokioCommandWrap;

#[cfg(windows)]
use std::{
    io,
    sync::{Arc, Mutex, PoisonError},
};

#[cfg(windows)]
use process_wrap::tokio::TokioCommandWrapper;
#[cfg(windows)]
use tokio::process::Child;
#[cfg(windows)]
use tracing::warn;
#[cfg(windows)]
use win32job::{ExtendedLimitInfo, Job, JobError};

/// Owns the kernel-level guarantee that one managed process outlives neither
/// its run nor the daemon.
pub(crate) struct Containment {
    /// Only ever read by dropping it: closing the last handle is what makes the
    /// kernel terminate the job's members.
    #[cfg(windows)]
    _job: Option<Job>,
}

/// A claim registered on a command that has not been spawned yet.
pub(crate) struct ArmedContainment {
    #[cfg(windows)]
    job: Arc<Mutex<Option<Job>>>,
}

impl Containment {
    /// Arms a claim on the process `command` is about to spawn.
    #[cfg(windows)]
    pub(crate) fn arm(command: &mut TokioCommandWrap) -> ArmedContainment {
        let job = Arc::new(Mutex::new(None));
        command.wrap(Claim(Arc::clone(&job)));
        ArmedContainment { job }
    }

    /// Unix has no equivalent guarantee here.
    ///
    /// The process session already groups descendants so a stop reaches the
    /// whole tree, but nothing terminates them when the daemon itself dies:
    /// they are reparented and keep running. Closing that gap is a separate
    /// piece of work.
    #[cfg(unix)]
    pub(crate) fn arm(_command: &mut TokioCommandWrap) -> ArmedContainment {
        ArmedContainment {}
    }
}

impl ArmedContainment {
    /// Takes ownership of what the claim caught, now that the command has been
    /// spawned.
    ///
    /// A process that could not be claimed still runs: losing the containment
    /// guarantee is worth reporting, but it is not worth refusing to start a
    /// service over.
    #[cfg(windows)]
    pub(crate) fn collect(self) -> Containment {
        Containment {
            _job: self
                .job
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take(),
        }
    }

    #[cfg(unix)]
    pub(crate) fn collect(self) -> Containment {
        Containment {}
    }
}

/// Puts a process into a kill-on-close job while it is still suspended.
#[cfg(windows)]
#[derive(Debug)]
struct Claim(Arc<Mutex<Option<Job>>>);

#[cfg(windows)]
impl TokioCommandWrapper for Claim {
    fn post_spawn(&mut self, child: &mut Child, _core: &TokioCommandWrap) -> io::Result<()> {
        // Reporting a failure here would abandon a process that is still
        // suspended, so an unclaimable process is warned about and left to run.
        match child.raw_handle() {
            Some(handle) => match claim_handle(handle as isize) {
                Ok(job) => {
                    *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(job);
                }
                Err(error) => warn!(
                    %error,
                    pid = child.id(),
                    "the managed process could not be contained and will outlive the daemon if it is killed"
                ),
            },
            None => warn!("the managed process exited before it could be contained"),
        }
        Ok(())
    }
}

#[cfg(windows)]
fn claim_handle(process: isize) -> Result<Job, JobError> {
    let mut limits = ExtendedLimitInfo::new();
    limits.limit_kill_on_job_close();
    let job = Job::create_with_limit_info(&limits)?;
    job.assign_process(process)?;
    Ok(job)
}

#[cfg(all(test, windows))]
mod tests {
    use std::{
        ffi::OsString,
        fs,
        path::PathBuf,
        process::Stdio,
        time::Duration,
    };

    use process_wrap::tokio::{JobObject, KillOnDrop, TokioChildWrapper};
    use tokio::time::{Instant, sleep};
    use uuid::Uuid;

    use super::*;
    use crate::process::spawn::NoWindow;

    /// Spawned exactly the way the process manager spawns a managed command, so
    /// the tests cover claiming a process that is already inside another job.
    fn spawn_managed(
        program: impl Into<OsString>,
        args: Vec<OsString>,
    ) -> (Box<dyn TokioChildWrapper>, Containment) {
        let mut wrapped = TokioCommandWrap::with_new(program.into(), |process| {
            process
                .args(args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
        });
        wrapped.wrap(KillOnDrop);
        wrapped.wrap(JobObject);
        // `NoWindow` has the last word on the creation flags, which means it is
        // also what keeps the process suspended long enough for the claim below
        // to cover its descendants. Leaving it out here would test a stack that
        // no longer exists.
        wrapped.wrap(NoWindow);
        let armed = Containment::arm(&mut wrapped);
        let child = wrapped.spawn().expect("the managed process should start");
        (child, armed.collect())
    }

    fn spawn_sleeper() -> (Box<dyn TokioChildWrapper>, Containment) {
        spawn_managed(
            "cmd",
            ["/c", "ping", "-n", "120", "127.0.0.1"]
                .map(OsString::from)
                .to_vec(),
        )
    }

    /// Unit tests run out of `target/<profile>/deps`, and cargo builds the
    /// crate's binaries into the profile directory above it.
    fn fixture() -> PathBuf {
        let mut path = std::env::current_exe().expect("the test binary should have a path");
        path.pop();
        if path.ends_with("deps") {
            path.pop();
        }
        let fixture = path.join("process-fixture.exe");
        assert!(
            fixture.is_file(),
            "the process fixture must be built for this test: {}",
            fixture.display()
        );
        fixture
    }

    async fn exited_within(child: &mut dyn TokioChildWrapper, limit: Duration) -> bool {
        let deadline = Instant::now() + limit;
        loop {
            if child
                .inner_mut()
                .try_wait()
                .expect("the child should be observable")
                .is_some()
            {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            sleep(Duration::from_millis(25)).await;
        }
    }

    #[tokio::test]
    async fn releasing_the_containment_kills_the_process_it_claimed() {
        let (mut child, containment) = spawn_sleeper();

        drop(containment);

        assert!(
            exited_within(child.as_mut(), Duration::from_secs(10)).await,
            "the process outlived the job that contained it, so kill-on-close never took effect"
        );
    }

    /// The root of a managed command is usually a shell or a launcher, and the
    /// server that holds the port is a descendant of it. Terminating only the
    /// root is exactly what leaves an orphan behind, so covering the descendant
    /// is what the containment actually has to prove.
    #[tokio::test]
    async fn releasing_the_containment_kills_descendants_too() {
        const DESCENDANT_WRITE_DELAY: Duration = Duration::from_secs(3);

        let marker = std::env::temp_dir().join(format!(
            "project-console-containment-{}-{}.marker",
            std::process::id(),
            Uuid::new_v4()
        ));
        // The fixture's root exits immediately, so only the job can still reach
        // the descendant that writes this marker.
        let (_child, containment) = spawn_managed(
            fixture(),
            vec![
                OsString::from("root-exit-with-child"),
                marker.clone().into_os_string(),
                OsString::from(DESCENDANT_WRITE_DELAY.as_millis().to_string()),
            ],
        );

        // Let the descendant exist before the claim is put to the test.
        sleep(Duration::from_millis(500)).await;
        drop(containment);

        sleep(DESCENDANT_WRITE_DELAY + Duration::from_secs(2)).await;
        let survived = marker.exists();
        let _ = fs::remove_file(&marker);
        assert!(
            !survived,
            "a descendant outlived the job that contained its tree"
        );
    }

    #[tokio::test]
    async fn one_run_releasing_does_not_disturb_another() {
        let (mut first, first_containment) = spawn_sleeper();
        let (mut second, second_containment) = spawn_sleeper();

        drop(first_containment);
        assert!(exited_within(first.as_mut(), Duration::from_secs(10)).await);
        assert!(
            !exited_within(second.as_mut(), Duration::from_millis(250)).await,
            "stopping one run must not take another down with it"
        );

        // Windows refuses to put a second process into a job that already has a
        // different parent, so this only passes while every run gets its own.
        drop(second_containment);
        assert!(
            exited_within(second.as_mut(), Duration::from_secs(10)).await,
            "the second run was never contained"
        );
    }
}
