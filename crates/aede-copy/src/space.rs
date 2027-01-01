use std::path::Path;

/// Bytes free on the volume holding a folder, when the platform will say.
///
/// `None` rather than a guess when it will not: refusing a copy on a number
/// nobody produced would be worse than not checking.
pub fn free_space(destination: &Path) -> Option<u64> {
    // POSIX output keeps long filesystem names on the data row and omits the
    // extra inode columns some platforms include by default.
    let output = std::process::Command::new("df")
        .args(["-P", "-k"])
        .arg(destination)
        .env("LC_ALL", "C")
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    parse_available_space(&String::from_utf8_lossy(&output.stdout))
}

fn parse_available_space(output: &str) -> Option<u64> {
    let columns: Vec<_> = output.lines().nth(1)?.split_ascii_whitespace().collect();
    // Both names can contain spaces and look like numeric columns. Only a
    // unique match gives us a space estimate to refuse a copy on.
    let mut candidates = columns.windows(6).filter_map(|columns| {
        let [_, blocks, used, available, capacity, _] = columns else {
            return None;
        };
        blocks.parse::<u64>().ok()?;
        used.parse::<u64>().ok()?;
        capacity.strip_suffix('%')?.parse::<u64>().ok()?;
        available.parse::<i128>().ok()
    });
    let available = candidates.next()?;
    if candidates.next().is_some() {
        return None;
    }
    u64::try_from(available.max(0)).ok()?.checked_mul(1024)
}

#[cfg(test)]
#[path = "space_tests.rs"]
mod tests;
