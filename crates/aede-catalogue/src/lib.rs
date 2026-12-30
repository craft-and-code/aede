//! Catalogue interchange primitives. Applications own their schemas and matching policies.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Default to a comma. Accept one field separator or the name "tab".
pub fn separator(option: Option<&str>) -> Result<char, String> {
    match option {
        None => Ok(','),
        Some("tab") => Ok('\t'),
        Some(value) => {
            let mut chars = value.chars();
            match (chars.next(), chars.next()) {
                (Some('"' | '\r' | '\n'), None) => {
                    Err("--separator cannot be a double quote, carriage return or newline".into())
                }
                (Some(c), None) => Ok(c),
                _ => Err(format!(
                    "--separator takes one character, or \"tab\": got \"{value}\""
                )),
            }
        }
    }
}

/// Append one RFC 4180 row using the selected separator.
pub fn push_row(out: &mut String, cells: &[String], separator: char) {
    let line: Vec<String> = cells.iter().map(|c| escape(c, separator)).collect();
    out.push_str(&line.join(&separator.to_string()));
    // CRLF, as RFC 4180 asks: it is what Excel expects, and every other reader
    // copes with it.
    out.push_str("\r\n");
}

/// Quotes a field when it has to be, doubling the quotes inside it.
///
/// Titles carry commas and quotation marks, and a few carry line breaks
/// left by a tagger. Getting this wrong shifts every following column.
pub fn escape(value: &str, separator: char) -> String {
    let needs_quotes = value.contains(separator)
        || value.contains('"')
        || value.contains('\n')
        || value.contains('\r');
    if !needs_quotes {
        return value.to_string();
    }
    format!("\"{}\"", value.replace('"', "\"\""))
}

/// Render a literal table with a header. Spreadsheet expressions are preserved verbatim.
pub fn csv(header: &[&str], rows: &[Vec<String>], separator: char) -> String {
    let mut out = String::new();
    push_row(
        &mut out,
        &header.iter().map(|s| (*s).into()).collect::<Vec<_>>(),
        separator,
    );
    for row in rows {
        push_row(&mut out, row, separator);
    }
    out
}

/// Keep the first occurrence of each report. An explicit argument makes its
/// validation mandatory even if directory discovery found the report first.
pub fn distinct_reports(paths: &[impl AsRef<Path>]) -> Result<Vec<(PathBuf, bool)>, String> {
    let mut found = Vec::new();
    for path in paths {
        collect_reports(path.as_ref(), &mut found)?;
    }
    let mut seen: BTreeMap<PathBuf, usize> = BTreeMap::new();
    let mut reports: Vec<(PathBuf, bool)> = Vec::new();
    for (path, explicit) in found {
        let identity = path.canonicalize().map_err(|error| {
            format!(
                "cannot resolve report input \"{}\": {error}",
                path.display()
            )
        })?;
        if let Some(&first) = seen.get(&identity) {
            reports[first].1 |= explicit;
        } else {
            seen.insert(identity, reports.len());
            reports.push((path, explicit));
        }
    }
    Ok(reports)
}

/// Gathers the reports named, walking a folder and everything under it.
///
/// Ignore hidden entries and never follow a directory symlink found during a walk.
fn collect_reports(path: &Path, out: &mut Vec<(PathBuf, bool)>) -> Result<(), String> {
    let metadata = std::fs::metadata(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            format!(
                "report input \"{}\" does not exist: {error}",
                path.display()
            )
        } else {
            format!(
                "cannot inspect report input \"{}\": {error}",
                path.display()
            )
        }
    })?;
    if metadata.is_file() {
        out.push((path.to_path_buf(), true));
        return Ok(());
    }
    if !metadata.is_dir() {
        return Err(format!(
            "report input \"{}\" must be a regular file or a directory",
            path.display()
        ));
    }
    let found = walk_for_reports(path)?;
    if found.is_empty() {
        return Err(format!("no .json report under \"{}\"", path.display()));
    }
    out.extend(found.into_iter().map(|path| (path, false)));
    Ok(())
}

/// Every `.json` file under a folder, sorted.
///
/// Sorted so that importing the same folder twice does the same thing twice:
/// when two reports describe the same file, the same one wins both times.
fn walk_for_reports(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut found = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        let entries = std::fs::read_dir(&current).map_err(|error| {
            format!(
                "cannot read report folder \"{}\": {error}",
                current.display()
            )
        })?;
        for entry in entries {
            let entry = entry.map_err(|error| {
                format!(
                    "cannot read an entry in report folder \"{}\": {error}",
                    current.display()
                )
            })?;
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }
            let kind = entry.file_type().map_err(|error| {
                format!("cannot read file type for \"{}\": {error}", path.display())
            })?;
            if kind.is_dir() {
                stack.push(path);
            } else if kind.is_file() && name.to_ascii_lowercase().ends_with(".json") {
                found.push(path);
            }
        }
    }
    found.sort();
    Ok(found)
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
