//! Only the configured Aède executable can start a job; client text is always an argument vector.
use crate::capture::{self, Pipe};
use aede_server::owned_process;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::Write,
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::{Arc, Mutex},
};

pub(crate) struct Job {
    child: Child,
    stdout: Pipe,
    stderr: Pipe,
    input: Arc<Mutex<(bool, Option<String>)>>,
    exit: Option<ExitStatus>,
    stopped: bool,
}
impl Job {
    fn update(&mut self) -> Result<(), String> {
        // Keep the parent unreaped while descendants retain inherited pipes. Its reserved
        // PID remains safe for owned process-group Stop even after the parent has exited.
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
            self.exit = self
                .child
                .try_wait()
                .map_err(|_| "Cannot read CLI process status")?;
        }
        Ok(())
    }
    fn stop(&mut self) -> Result<(), String> {
        self.update()?;
        if self.exit.is_none() {
            if owned_process::terminate(&mut self.child).is_err() {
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
            "success":self.exit.map(|e|e.success()),"stopped":self.stopped,"stdout":stdout,"stderr":stderr,
            "input_complete":input.0,"input_error":input.1}),
        )
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        if let Err(error) = self.stop() {
            eprintln!("aede-mcp cleanup: {error}");
        }
    }
}
pub(crate) struct Jobs {
    executable: PathBuf,
    data: PathBuf,
    next: u64,
    closed: bool,
    jobs: BTreeMap<u64, Job>,
}
impl Jobs {
    pub(crate) fn new(executable: PathBuf, data: PathBuf) -> Result<Self, String> {
        if !data.is_absolute() || !executable.is_absolute() || !executable.is_file() {
            return Err(
                "CLI executable and catalogue directory need absolute paths; executable must exist"
                    .into(),
            );
        }
        Ok(Self {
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
            return Err(
                "Invalid CLI arguments/input; the catalogue directory is fixed by AEDE_MCP_DATA"
                    .into(),
            );
        }
        for job in self.jobs.values_mut() {
            job.update()?;
        }
        if self.jobs.values().filter(|j| j.exit.is_none()).count() >= 4 {
            return Err("Four CLI jobs are already running; finish or stop one first".into());
        }
        while self.jobs.len() >= 16 {
            let id = self
                .jobs
                .iter()
                .find(|(_, j)| j.exit.is_some())
                .map(|(id, _)| *id)
                .ok_or("CLI job retention limit reached")?;
            self.jobs.remove(&id);
        }
        self.next = self
            .next
            .checked_add(1)
            .ok_or("CLI job identifier limit reached")?;
        let mut command = Command::new(&self.executable);
        command
            .args(arguments)
            .env("AEDE_HOME", &self.data)
            .stdin(if input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        owned_process::isolate(&mut command);
        let mut child = command
            .spawn()
            .map_err(|_| "Could not start configured Aède executable")?;
        let prepare = || -> Result<_, String> {
            let stdout = capture::drain(child.stdout.take().ok_or("Missing CLI output pipe")?)?;
            let stderr = capture::drain(child.stderr.take().ok_or("Missing CLI error pipe")?)?;
            let error = Arc::new(Mutex::new((input.is_none(), None)));
            if let Some(input) = input {
                let mut writer = child.stdin.take().ok_or("Missing CLI input pipe")?;
                let held = error.clone();
                std::thread::Builder::new()
                    .name("aede-mcp-input".into())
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
                if let Err(cleanup) =
                    owned_process::terminate(&mut child).and_then(|_| child.wait().map(|_| ()))
                {
                    return Err(format!("{error}; process cleanup failed: {cleanup}"));
                }
                return Err(error);
            }
        };
        self.jobs.insert(
            self.next,
            Job {
                child,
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
pub(crate) fn configured_paths() -> Result<(PathBuf, PathBuf), Box<dyn std::error::Error>> {
    let data = PathBuf::from(std::env::var_os("AEDE_MCP_DATA").ok_or("Set AEDE_MCP_DATA")?);
    let executable = match std::env::var_os("AEDE_MCP_CLI") {
        Some(path) => PathBuf::from(path),
        None => std::env::current_exe()?
            .parent()
            .unwrap_or(Path::new("."))
            .join(format!("aede{}", std::env::consts::EXE_SUFFIX)),
    };
    Ok((executable, data))
}

#[cfg(test)]
#[path = "jobs_tests.rs"]
mod tests;
