//! An interactive fingerprint request owns and retires its bounded helper process.
use super::*;
use std::time::Duration;

/// Compute without writing media, with a deadline, bounded output and caller cancellation.
pub fn of_checked(
    program: &std::path::Path,
    path: &std::path::Path,
    timeout: Duration,
    mut current: impl FnMut() -> Result<(), String>,
) -> Result<Fingerprint, String> {
    current()?;
    let path = local_file(path)?;
    let output = aede_process::capture(
        Command::new(program).args(["-length", "0"]).arg(path),
        "fingerprint",
        4 * 1024 * 1024,
        16 * 1024,
        timeout,
        &mut current,
    )?;
    if !output.status.success() {
        return Err(said(&output.stderr));
    }
    current()?;
    read_fpcalc(&String::from_utf8_lossy(&output.stdout))
}

#[cfg(test)]
#[path = "fingerprint_process_tests.rs"]
mod tests;
