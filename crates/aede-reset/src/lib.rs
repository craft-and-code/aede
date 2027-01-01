//! Shared safeguards for the catalogue reset commands.
#![forbid(unsafe_code)]
use std::io::{self, BufRead, Write};
use std::path::Path;

mod target;
pub use target::Target;

/// Hosts determine whether an interactive prompt is appropriate. A short
/// answer, an empty line or end of input always declines the operation.
pub fn confirm(mut input: impl BufRead, mut output: impl Write) -> io::Result<bool> {
    write!(output, "  Type \"yes\" to confirm: ")?;
    output.flush()?;
    let mut answer = String::new();
    input.read_line(&mut answer)?;
    Ok(answer.trim().eq_ignore_ascii_case("yes"))
}

/// Prepare the arguments before clearing any data. A standalone scan with
/// no roots cannot recover an installation that no longer watches folders.
pub fn rebuild_arguments(
    data: &Path,
    roots: impl IntoIterator<Item = impl AsRef<str>>,
) -> io::Result<Option<String>> {
    let roots: Vec<_> = roots
        .into_iter()
        .map(|root| shell_arg(root.as_ref()))
        .collect();
    if roots.is_empty() {
        return Ok(None);
    }
    let data = std::path::absolute(data)?;
    let data = shell_arg(&data.to_string_lossy());
    Ok(Some(format!("--data {data} -- {}", roots.join(" "))))
}

/// One copyable Bash or Zsh argument, with control characters kept off the terminal.
pub fn shell_arg(value: &str) -> String {
    use std::fmt::Write as _;

    if !value.chars().any(char::is_control) {
        return format!("'{}'", value.replace('\'', "'\\''"));
    }

    // ANSI-C quoting restores controls only when the shell reads the argument.
    let mut quoted = String::from("$'");
    for ch in value.chars() {
        match ch {
            '\n' => quoted.push_str("\\n"),
            '\r' => quoted.push_str("\\r"),
            '\t' => quoted.push_str("\\t"),
            '\'' | '\\' => {
                quoted.push('\\');
                quoted.push(ch);
            }
            ch if ch.is_control() => {
                let mut utf8 = [0; 4];
                for byte in ch.encode_utf8(&mut utf8).bytes() {
                    let _ = write!(quoted, "\\{byte:03o}");
                }
            }
            ch => quoted.push(ch),
        }
    }
    quoted.push('\'');
    quoted
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
