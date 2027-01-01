//! Non-interactive helpers with bounded diagnostics for private staged exports.
#![forbid(unsafe_code)]
use std::io::Read;
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Drains a helper's error pipe while retaining only its last 4096 bytes.
///
/// Reading to EOF keeps a verbose child from blocking on a full pipe. A bounded
/// tail keeps a corrupt source's repeated decoder errors out of process memory.
pub fn diagnostic_tail(mut input: impl Read) -> std::io::Result<Vec<u8>> {
    let mut tail = Vec::new();
    let mut buffer = [0; 1024];
    loop {
        let count = match input.read(&mut buffer) {
            Ok(count) => count,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        if count == 0 {
            return Ok(tail);
        }
        tail.extend_from_slice(&buffer[..count]);
        if tail.len() > 4096 {
            tail.drain(..tail.len() - 4096);
        }
    }
}

/// Drain the error pipe even for verbose failures. Callers must still
/// check the generated file after a successful exit.
pub fn run(command: &mut Command, tool: &str) -> Result<(), String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{tool} could not be run: {e}"))?;
    let Some(stderr) = child.stderr.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(format!("{tool} did not open its error pipe"));
    };
    // Only stderr is piped, so draining before wait cannot block on stdout.
    let diagnostic = diagnostic_tail(stderr);
    if diagnostic.is_err() {
        let _ = child.kill();
    }
    let status = child
        .wait()
        .map_err(|error| format!("{tool} could not be reaped: {error}"))?;
    let diagnostic = diagnostic.map_err(|error| format!("cannot read {tool} errors: {error}"))?;
    if status.success() {
        return Ok(());
    }
    Err(failure(tool, &diagnostic))
}

/// Describe the last two nonempty diagnostic lines after a failed exit.
pub fn failure(tool: &str, diagnostic: &[u8]) -> String {
    let said = String::from_utf8_lossy(diagnostic);
    let reason: Vec<&str> = said.lines().filter(|l| !l.trim().is_empty()).collect();
    let tail = reason
        .iter()
        .rev()
        .take(2)
        .rev()
        .copied()
        .collect::<Vec<_>>()
        .join("; ");
    match tail.is_empty() {
        true => format!("{tool} failed without saying why"),
        false => format!("{tool}: {tail}"),
    }
}

fn read(mut stream: impl Read, limit: usize, tool: &str) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    stream
        .by_ref()
        .take((limit as u64).saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > limit {
        return Err(format!("{tool} helper output exceeds its limit"));
    }
    Ok(bytes)
}

/// Capture a direct helper with separate hard byte limits and a deadline.
/// The caller checks the status and interprets both streams. The cancellation
/// callback runs on the calling thread, including immediately after spawn.
/// Use a trusted executable that does not hand its pipes to background jobs.
pub fn capture(
    command: &mut Command,
    tool: &str,
    stdout_limit: usize,
    stderr_limit: usize,
    timeout: Duration,
    mut current: impl FnMut() -> Result<(), String>,
) -> Result<Output, String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{tool} could not be run: {e}"))?;
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(format!("{tool} pipes unavailable"));
    };
    let failed = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let out = scope.spawn(|| {
            read(stdout, stdout_limit, tool).inspect_err(|_| failed.store(true, Ordering::Relaxed))
        });
        let err = scope.spawn(|| {
            read(stderr, stderr_limit, tool).inspect_err(|_| failed.store(true, Ordering::Relaxed))
        });
        let started = Instant::now();
        let result = loop {
            if let Err(error) = current() {
                break Err(error);
            }
            if failed.load(Ordering::Relaxed) {
                break Err(format!("{tool} reader failed"));
            }
            if started.elapsed() >= timeout {
                break Err(format!("{tool} analysis timed out"));
            }
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Err(error) => break Err(error.to_string()),
                Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            }
        };
        if result.is_err() {
            let _ = child.kill();
        }
        let _ = child.wait();
        let stdout = out.join().map_err(|_| format!("{tool} reader failed"))??;
        let stderr = err.join().map_err(|_| format!("{tool} reader failed"))??;
        Ok(Output {
            status: result?,
            stdout,
            stderr,
        })
    })
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
