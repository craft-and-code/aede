//! Owned command groups keep worker cancellation separate from the engine and its player.
//! Only process handles created by the caller are accepted; no external PID is admitted.
use std::io;
use std::process::{Child, Command, Stdio};

#[cfg(windows)]
#[path = "owned_process_windows.rs"]
mod windows_job;

/// A group lease that can stop owned descendants even after the leader exits.
pub struct ProcessGroup {
    #[cfg(windows)]
    job: windows_job::Job,
}

impl ProcessGroup {
    /// Spawn the group leader and retain ownership until its output is collected.
    pub fn spawn(command: &mut Command) -> io::Result<(Child, Self)> {
        #[cfg(windows)]
        {
            let (child, job) = windows_job::Job::spawn(command)?;
            Ok((child, Self { job }))
        }
        #[cfg(not(windows))]
        {
            isolate(command);
            Ok((command.spawn()?, Self {}))
        }
    }

    /// Stop the group before reaping the leader on Unix.
    pub fn terminate(&self, child: &mut Child) -> io::Result<()> {
        #[cfg(windows)]
        {
            let _ = child;
            self.job.terminate()
        }
        #[cfg(not(windows))]
        terminate(child)
    }
}

/// Isolate a newly spawned owned command from the engine process group.
pub fn isolate(command: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(not(unix))]
    let _ = command;
}

/// Only a still-running Child supplied by this runner is accepted; no client PID or shell text is used.
pub fn terminate(child: &mut Child) -> io::Result<()> {
    #[cfg(unix)]
    let status = Command::new("/bin/kill")
        .args(["-KILL", "--", &format!("-{}", child.id())])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    #[cfg(windows)]
    let status = Command::new("taskkill.exe")
        .args(["/PID", &child.id().to_string(), "/T", "/F"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    #[cfg(any(unix, windows))]
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(
            "system refused to terminate the administrative process tree",
        ))
    }
    #[cfg(not(any(unix, windows)))]
    child.kill()
}
