//! An interactive fingerprint request owns and retires its bounded helper process.
use super::*;
use std::{
    io::Read,
    process::Stdio,
    time::{Duration, Instant},
};

fn read(mut stream: impl Read, limit: usize) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    stream
        .by_ref()
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > limit {
        return Err("fingerprint helper output exceeds its limit".into());
    }
    Ok(bytes)
}

/// Compute without writing media, with a deadline, bounded output and caller cancellation.
pub fn of_checked(
    program: &std::path::Path,
    path: &std::path::Path,
    timeout: Duration,
    current: impl FnMut() -> Result<(), String>,
) -> Result<Fingerprint, String> {
    // Zero asks fpcalc for the complete input.
    of_first_seconds(program, path, 0, timeout, current)
}

/// [`of_checked`] over the first `length` seconds. The reported duration stays that of the file.
pub fn of_first_seconds(
    program: &std::path::Path,
    path: &std::path::Path,
    length: u32,
    timeout: Duration,
    mut current: impl FnMut() -> Result<(), String>,
) -> Result<Fingerprint, String> {
    current()?;
    let path = local_file(path)?;
    let mut child = Command::new(program)
        .args(["-length", &length.to_string()])
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let stdout = child
        .stdout
        .take()
        .ok_or("fingerprint stdout unavailable")?;
    let stderr = child
        .stderr
        .take()
        .ok_or("fingerprint stderr unavailable")?;
    std::thread::scope(|scope| {
        let out = scope.spawn(move || read(stdout, 4 * 1024 * 1024));
        let err = scope.spawn(move || read(stderr, 16 * 1024));
        let started = Instant::now();
        let result = loop {
            if let Err(error) = current() {
                break Err(error);
            }
            if started.elapsed() >= timeout {
                break Err("fingerprint analysis timed out".into());
            }
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Err(error) => break Err(error.to_string()),
                Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            }
        };
        if result.is_err() {
            let _ = child.kill();
        }
        let _ = child.wait();
        let stdout = out.join().map_err(|_| "fingerprint reader failed")??;
        let stderr = err.join().map_err(|_| "fingerprint reader failed")??;
        if !result?.success() {
            return Err(said(&stderr));
        }
        current()?;
        read_fpcalc(&String::from_utf8_lossy(&stdout))
    })
}

#[cfg(test)]
#[path = "fingerprint_process_tests.rs"]
mod tests;
