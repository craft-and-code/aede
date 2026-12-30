//! Only the configured executable can start a job; client text is always an argument vector.
use crate::capture::{self, Pipe};
use crate::{Profile, owned_process::ProcessGroup};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::Write,
    path::PathBuf,
    process::{Child, Command, ExitStatus, Stdio},
    sync::{Arc, Mutex},
};

struct Job {
    child: Child,
    group: ProcessGroup,
    stdout: Pipe,
    stderr: Pipe,
    input: Arc<Mutex<(bool, Option<String>)>>,
    exit: Option<ExitStatus>,
    stopped: bool,
}
impl Job {
    fn update(&mut self) -> Result<(), String> {
        // Keep the Unix leader PID reserved while descendants retain inherited pipes.
        if self.exit.is_none()
            && self
                .stdout
                .lock()
                .map_err(|_| "CLI output unavailable")?
                .complete()
            && self
                .stderr
                .lock()
                .map_err(|_| "CLI output unavailable")?
                .complete()
            && self
                .input
                .lock()
                .map_err(|_| "CLI input status unavailable")?
                .0
        {
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            if !self.retire_exited_group()? {
                return Ok(());
            }
            self.exit = self
                .child
                .try_wait()
                .map_err(|_| "Cannot read CLI process status")?;
        }
        Ok(())
    }

    // A descendant can close both output pipes and keep working. Observe the
    // leader without reaping it so the group ID cannot be reused under us.
    // On Windows the job object owns descendants independently of the PID.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn retire_exited_group(&mut self) -> Result<bool, String> {
        use rustix::process::{Pid, WaitId, WaitIdOptions, waitid};

        let pid = Pid::from_child(&self.child);
        let flags = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
        let status = rustix::io::retry_on_intr(|| waitid(WaitId::Pid(pid), flags))
            .map_err(|error| format!("Cannot inspect CLI process status: {error}"))?;
        if !status.is_some_and(|s| s.exited() || s.killed() || s.dumped()) {
            return Ok(false);
        }
        if let Err(error) = self.group.terminate(&mut self.child) {
            // Darwin returns EPERM for a group containing only its zombie
            // leader. This exception applies only after observing exit.
            let empty = error.raw_os_error() == Some(rustix::io::Errno::SRCH.raw_os_error())
                || (cfg!(target_os = "macos")
                    && error.kind() == std::io::ErrorKind::PermissionDenied);
            if !empty {
                return Err(format!("Cannot retire owned CLI process group: {error}"));
            }
        }
        Ok(true)
    }

    fn stop(&mut self) -> Result<(), String> {
        self.update()?;
        if self.exit.is_none() {
            if self.group.terminate(&mut self.child).is_err() {
                // Completion between try_wait and termination is a successful natural exit.
                self.update()?;
                if self.exit.is_none() {
                    return Err("Cannot stop owned CLI process group".into());
                }
                return Ok(());
            }
            self.exit = Some(
                self.child
                    .wait()
                    .map_err(|_| "Cannot reap stopped CLI process")?,
            );
            self.stopped = true;
        }
        Ok(())
    }
    fn snapshot(&mut self, id: u64) -> Result<Value, String> {
        self.update()?;
        let stdout = self
            .stdout
            .lock()
            .map_err(|_| "CLI output unavailable")?
            .snapshot();
        let stderr = self
            .stderr
            .lock()
            .map_err(|_| "CLI output unavailable")?
            .snapshot();
        let input = self
            .input
            .lock()
            .map_err(|_| "CLI input status unavailable")?;
        Ok(
            json!({"job":id,"running":self.exit.is_none(),"exit_code":self.exit.and_then(|e|e.code()),
            "success":self.exit.map(|e|e.success() && !self.stopped),"stopped":self.stopped,"stdout":stdout,"stderr":stderr,
            "input_complete":input.0,"input_error":input.1}),
        )
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        if let Err(error) = self.stop() {
            eprintln!("MCP CLI cleanup: {error}");
        }
    }
}
pub(crate) struct Jobs {
    profile: Profile,
    executable: PathBuf,
    data: PathBuf,
    next: u64,
    closed: bool,
    jobs: BTreeMap<u64, Job>,
}
impl Jobs {
    pub(crate) fn new(
        profile: Profile,
        executable: PathBuf,
        data: PathBuf,
    ) -> Result<Self, String> {
        if !data.is_absolute() || !executable.is_absolute() || !executable.is_file() {
            return Err(
                "CLI executable and catalogue directory need absolute paths; executable must exist"
                    .into(),
            );
        }
        match data.metadata() {
            Ok(meta) if meta.is_dir() => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            _ => {
                return Err(format!(
                    "{} must name a catalogue directory",
                    profile.data_env
                ));
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let meta = executable.metadata().map_err(|error| error.to_string())?;
            if meta.permissions().mode() & 0o111 == 0 {
                return Err(format!("{} must name an executable file", profile.cli_env));
            }
        }
        Ok(Self {
            profile,
            executable,
            data,
            next: 0,
            closed: false,
            jobs: BTreeMap::new(),
        })
    }
    pub(crate) fn start(
        &mut self,
        arguments: Vec<String>,
        input: Option<String>,
    ) -> Result<Value, String> {
        if self.closed {
            return Err("CLI jobs are closed".into());
        }
        if arguments.len() > 1024
            || arguments.iter().map(String::len).sum::<usize>() > 128 * 1024
            || arguments
                .iter()
                .any(|a| a.contains('\0') || a == "--data" || a.starts_with("--data="))
            || input.as_ref().is_some_and(|s| s.len() > 1024 * 1024)
        {
            return Err(format!(
                "Invalid CLI arguments/input; the catalogue directory is fixed by {}",
                self.profile.data_env
            ));
        }
        for job in self.jobs.values_mut() {
            job.update()?;
        }
        if self.jobs.values().filter(|j| j.exit.is_none()).count() >= 4 {
            return Err("Four CLI jobs are already running; finish or stop one first".into());
        }
        // Reserve capacity logically. A failed spawn must leave all previous
        // results and the next public identifier untouched.
        let evict = if self.jobs.len() >= 16 {
            let id = self
                .jobs
                .iter()
                .find(|(_, j)| j.exit.is_some())
                .map(|(id, _)| *id)
                .ok_or("CLI job retention limit reached")?;
            Some(id)
        } else {
            None
        };
        let next = self
            .next
            .checked_add(1)
            .ok_or("CLI job identifier limit reached")?;
        let mut command = Command::new(&self.executable);
        command
            .args(arguments)
            .env(self.profile.home_env, &self.data)
            .stdin(if input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let (mut child, group) = ProcessGroup::spawn(&mut command).map_err(|error| {
            format!(
                "Could not start configured {} executable: {error}",
                self.profile.name
            )
        })?;
        let prepare = || -> Result<_, String> {
            let stdout = capture::drain(child.stdout.take().ok_or("Missing CLI output pipe")?)?;
            let stderr = capture::drain(child.stderr.take().ok_or("Missing CLI error pipe")?)?;
            let error = Arc::new(Mutex::new((input.is_none(), None)));
            if let Some(input) = input {
                let mut writer = child.stdin.take().ok_or("Missing CLI input pipe")?;
                let held = error.clone();
                std::thread::Builder::new()
                    .name("mcp-cli-input".into())
                    .spawn(move || {
                        let failed = writer.write_all(input.as_bytes()).is_err();
                        drop(writer);
                        if let Ok(mut state) = held.lock() {
                            *state = (
                                true,
                                failed.then(|| "Could not deliver all supplied CLI input".into()),
                            );
                        }
                    })
                    .map_err(|_| "Could not start CLI input writer")?;
            }
            Ok((stdout, stderr, error))
        };
        let (stdout, stderr, input) = match prepare() {
            Ok(parts) => parts,
            Err(error) => {
                if let Err(cleanup) = group
                    .terminate(&mut child)
                    .and_then(|_| child.wait().map(|_| ()))
                {
                    return Err(format!("{error}; process cleanup failed: {cleanup}"));
                }
                return Err(error);
            }
        };
        if let Some(id) = evict {
            self.jobs.remove(&id);
        }
        self.next = next;
        self.jobs.insert(
            next,
            Job {
                child,
                group,
                stdout,
                stderr,
                input,
                exit: None,
                stopped: false,
            },
        );
        self.status(self.next, false)
    }
    pub(crate) fn status(&mut self, id: u64, stop: bool) -> Result<Value, String> {
        let job = self.jobs.get_mut(&id).ok_or("Unknown or expired CLI job")?;
        if stop {
            job.stop()?;
        }
        job.snapshot(id)
    }
    pub(crate) fn close(&mut self) {
        self.closed = true;
        self.jobs.clear();
    }
}
#[cfg(test)]
#[path = "jobs_tests.rs"]
mod tests;
