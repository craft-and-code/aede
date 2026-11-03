//! Terminal presentation: colours, aligned tables, bars.
//!
//! Two constraints guide this module. First, display width: an accented
//! character takes several bytes but a single column, so aligning on `len()`
//! would produce crooked tables. Then restraint: colours disappear as soon as
//! the output is not a terminal, so that `aede stats > file.txt` stays
//! readable.

#[path = "ui_spectrum.rs"]
pub(crate) mod spectrum;

use std::io::IsTerminal;
use std::sync::atomic::{AtomicBool, Ordering};

static COLOR_ENABLED: AtomicBool = AtomicBool::new(true);
const STYLES: [&str; 7] = ["[0m", "[1m", "[2m", "[31m", "[32m", "[33m", "[36m"];

pub fn init_color(force_off: bool) {
    let enabled = !force_off && is_interactive() && std::env::var_os("NO_COLOR").is_none();
    COLOR_ENABLED.store(enabled, Ordering::Relaxed);
}

/// `true` when the output goes to a terminal.
///
/// A progress line redrawn with a carriage return is meant for a human
/// watching; piped into a file it turns into thousands of useless lines.
pub fn is_interactive() -> bool {
    std::io::stdout().is_terminal()
        || (std::env::var_os("AEDE_DELEGATED_CHILD").is_some()
            && std::env::var_os("AEDE_DELEGATED_STDOUT_TTY").is_some())
}

/// Shows untrusted text literally, without terminal control instructions.
///
/// Paragraph newlines and tabs remain readable. Other C0/C1 controls, including
/// ESC, BEL and carriage return, are escaped; storage and machine exports keep
/// the original text. Apply this before adding Aède's own colour sequences.
pub fn literal(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch.is_control() && !matches!(ch, '\n' | '\t') {
            out.extend(ch.escape_default());
        } else {
            out.push(ch);
        }
    }
    out
}

/// Animate a temporary line while a blocking operation runs. The operation
/// must not print until it returns; redirected output gets no animation.
pub fn with_loading<T>(message: &str, operation: impl FnOnce() -> T) -> T {
    with_loading_output(std::io::stdout(), is_interactive(), message, operation)
}

fn with_loading_output<T>(
    mut output: impl std::io::Write + Send,
    interactive: bool,
    message: &str,
    operation: impl FnOnce() -> T,
) -> T {
    if !interactive {
        return operation();
    }
    // Flush before starting the request, so even a short wait is visible.
    if write!(output, "\r  | {message}")
        .and_then(|_| output.flush())
        .is_err()
    {
        return operation();
    }
    std::thread::scope(|scope| {
        let (stop, stopped) = std::sync::mpsc::channel::<()>();
        scope.spawn(move || {
            let frames = ['/', '-', '\\', '|'];
            let mut frame = 0;
            while matches!(
                stopped.recv_timeout(std::time::Duration::from_millis(100)),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout)
            ) {
                if write!(output, "\r  {} {message}", frames[frame])
                    .and_then(|_| output.flush())
                    .is_err()
                {
                    break;
                }
                frame = (frame + 1) % frames.len();
            }
            // Presentation is best effort if the terminal has gone away.
            let _ = write!(output, "\r{}\r", " ".repeat(display_width(message) + 4))
                .and_then(|_| output.flush());
        });
        let result = operation();
        // Disconnecting also stops and clears the line when operation unwinds.
        drop(stop);
        result
    })
}

fn colorize(code: &str, text: &str) -> String {
    colorize_with_color(code, text, color_enabled())
}

pub(crate) fn color_enabled() -> bool {
    COLOR_ENABLED.load(Ordering::Relaxed)
}

pub(crate) fn colorize_with_color(code: &str, text: &str, enabled: bool) -> String {
    let text = literal_styled_with_color(text, enabled);
    if enabled {
        format!("\x1b[{code}m{text}\x1b[0m")
    } else {
        text
    }
}

// Keep only the handful of SGR colour/style sequences produced by this module,
// so nested styling still works. OSC, cursor movement, erase and C1 controls
// remain literal even in a pre-coloured table cell.
fn literal_styled(text: &str) -> String {
    literal_styled_with_color(text, COLOR_ENABLED.load(Ordering::Relaxed))
}

fn literal_styled_with_color(text: &str, enabled: bool) -> String {
    let mut parts = text.split('\x1b');
    let mut out = literal(parts.next().unwrap_or_default());
    for part in parts {
        if let Some(prefix) = STYLES.into_iter().find(|prefix| part.starts_with(prefix)) {
            if enabled {
                out.push('\x1b');
                out.push_str(prefix);
            }
            out.push_str(&literal(&part[prefix.len()..]));
        } else {
            out.push_str("\\u{1b}");
            out.push_str(&literal(part));
        }
    }
    out
}

pub fn bold(text: &str) -> String {
    colorize("1", text)
}
pub fn dim(text: &str) -> String {
    colorize("2", text)
}
pub fn cyan(text: &str) -> String {
    colorize("36", text)
}
pub fn green(text: &str) -> String {
    colorize("32", text)
}
pub fn yellow(text: &str) -> String {
    colorize("33", text)
}
pub fn red(text: &str) -> String {
    colorize("31", text)
}

/// Approximate display width of a string, in terminal columns.
///
/// We count Unicode characters, not bytes, and give two columns to ideographs
/// and emoji. Aède's complete style sequences use no columns. This is an
/// approximation rather than full grapheme segmentation.
pub fn display_width(text: &str) -> usize {
    display_units(text).map(|(_, width)| width).sum()
}

// Treat our complete SGR sequences as indivisible zero-column units. Both
// alignment and shortening must measure the same visible text, including its
// combining marks; cutting an escape sequence would print broken controls.
fn display_units(mut text: &str) -> impl Iterator<Item = (&str, usize)> {
    std::iter::from_fn(move || {
        let ch = text.chars().next()?;
        let (length, width) = match text
            .strip_prefix('\x1b')
            .and_then(|tail| STYLES.into_iter().find(|prefix| tail.starts_with(prefix)))
        {
            Some(prefix) => (prefix.len() + 1, 0),
            None => (
                ch.len_utf8(),
                if is_combining(ch) {
                    0
                } else if is_wide(ch) {
                    2
                } else {
                    1
                },
            ),
        };
        let (unit, rest) = text.split_at(length);
        text = rest;
        Some((unit, width))
    })
}

fn is_combining(c: char) -> bool {
    matches!(c as u32, 0x0300..=0x036F | 0x1AB0..=0x1AFF | 0x20D0..=0x20FF)
}

fn is_wide(c: char) -> bool {
    matches!(
        c as u32,
        0x1100..=0x115F
            | 0x2E80..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFF00..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x1F300..=0x1FAFF
    )
}

/// Truncates to `max` columns, adding an ellipsis when needed.
pub fn truncate(text: &str, max: usize) -> String {
    if display_width(text) <= max || max == 0 {
        return text.to_string();
    }
    let mut out = String::new();
    let mut width = 0;
    for (unit, w) in display_units(text) {
        if width + w > max.saturating_sub(1) {
            break;
        }
        out.push_str(unit);
        width += w;
    }
    let styled = out.contains('\x1b');
    out.push('…');
    if styled {
        out.push_str("\x1b[0m");
    }
    out
}

/// Breaks a paragraph into lines of at most `max` columns.
///
/// Everything else in this file shortens text to fit a column, because a table
/// cell that grows breaks the table. A paragraph is the one thing here that is
/// meant to be *read* rather than scanned, and shortening it to 34 characters
/// would not be a summary but a tease — so it is wrapped instead.
///
/// A word longer than the width is left alone rather than cut: a URL split
/// across two lines is a URL nobody can click, and one long line is the lesser
/// harm.
pub fn wrap(text: &str, max: usize) -> Vec<String> {
    if max == 0 {
        return vec![text.to_string()];
    }
    let mut lines: Vec<String> = Vec::new();
    let mut line = String::new();
    let mut width = 0;
    for word in text.split_whitespace() {
        let w = display_width(word);
        // `+ 1` for the space this word would need after a non-empty line.
        if width > 0 && width + 1 + w > max {
            lines.push(std::mem::take(&mut line));
            width = 0;
        }
        if width > 0 {
            line.push(' ');
            width += 1;
        }
        line.push_str(word);
        width += w;
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

/// Truncates to `max` columns by dropping the **start** of the text.
///
/// For a file path, the end is what identifies the file. Cutting the tail off
/// `/temporary/cache/with/a/long/generated/directory/name/bad.flac` leaves a
/// row that names no file at all.
pub fn truncate_start(text: &str, max: usize) -> String {
    if display_width(text) <= max || max == 0 {
        return text.to_string();
    }
    let mut skip = display_width(text) - max.saturating_sub(1);
    let mut skipping = true;
    let mut out = String::from("…");
    for (unit, width) in display_units(text) {
        if width == 0 {
            // Keep style changes from the omitted prefix so the surviving
            // suffix retains its style, but do not leave an orphaned accent.
            if unit.starts_with('\x1b') || !skipping {
                out.push_str(unit);
            }
        } else if skip > 0 {
            skip = skip.saturating_sub(width);
        } else {
            skipping = false;
            out.push_str(unit);
        }
    }
    out
}

/// Pads on the right up to `width` columns.
pub fn pad(text: &str, width: usize) -> String {
    let current = display_width(text);
    if current >= width {
        text.to_string()
    } else {
        format!("{text}{}", " ".repeat(width - current))
    }
}

/// Pads on the left up to `width` columns.
pub fn pad_left(text: &str, width: usize) -> String {
    let current = display_width(text);
    if current >= width {
        text.to_string()
    } else {
        format!("{}{text}", " ".repeat(width - current))
    }
}

/// Column alignment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Align {
    Left,
    Right,
}

/// Aligned table, with an underlined header.
pub struct Table {
    headers: Vec<String>,
    aligns: Vec<Align>,
    /// Maximum width per column; 0 = unlimited.
    limits: Vec<usize>,
    /// Columns whose overflow is cut from the start rather than from the end.
    keep_end: Vec<bool>,
    rows: Vec<Vec<String>>,
    show_header: bool,
}

impl Table {
    pub fn new(headers: &[&str]) -> Self {
        Table {
            headers: headers.iter().map(|h| h.to_string()).collect(),
            aligns: vec![Align::Left; headers.len()],
            limits: vec![0; headers.len()],
            keep_end: vec![false; headers.len()],
            rows: Vec::new(),
            show_header: true,
        }
    }

    /// Table of values without a header row: for the "label → value" cards,
    /// where an empty header would be noise.
    pub fn plain(columns: usize) -> Self {
        let mut table = Table::new(&vec![""; columns]);
        table.show_header = false;
        table
    }

    pub fn align(mut self, index: usize, align: Align) -> Self {
        if let Some(slot) = self.aligns.get_mut(index) {
            *slot = align;
        }
        self
    }

    pub fn limit(mut self, index: usize, max: usize) -> Self {
        if let Some(slot) = self.limits.get_mut(index) {
            *slot = max;
        }
        self
    }

    /// Bounds a column like [`Table::limit`], but keeps its **end** when it
    /// overflows. For paths, where the file name is the informative part.
    pub fn path_limit(mut self, index: usize, max: usize) -> Self {
        if let Some(slot) = self.limits.get_mut(index) {
            *slot = max;
        }
        if let Some(slot) = self.keep_end.get_mut(index) {
            *slot = true;
        }
        self
    }

    pub fn push(&mut self, row: Vec<String>) {
        self.rows.push(row);
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn render(&self) -> String {
        if self.rows.is_empty() {
            return dim("  (no results)\n");
        }
        let columns = self.headers.len();
        let mut widths: Vec<usize> = self.headers.iter().map(|h| display_width(h)).collect();

        let cells: Vec<Vec<String>> = self
            .rows
            .iter()
            .map(|row| {
                row.iter()
                    .enumerate()
                    .map(|(i, cell)| {
                        let cell = literal_styled(cell).replace(['\n', '\t'], " ");
                        let limit = self.limits.get(i).copied().unwrap_or(0);
                        match (limit > 0, self.keep_end.get(i).copied().unwrap_or(false)) {
                            (true, true) => truncate_start(&cell, limit),
                            (true, false) => truncate(&cell, limit),
                            (false, _) => cell,
                        }
                    })
                    .collect()
            })
            .collect();

        for row in &cells {
            for (i, cell) in row.iter().enumerate().take(columns) {
                widths[i] = widths[i].max(display_width(cell));
            }
        }

        let mut out = String::new();
        if !self.show_header {
            for row in &cells {
                self.render_row(&mut out, row, &widths);
            }
            return out;
        }
        // Header
        out.push_str("  ");
        for (i, header) in self.headers.iter().enumerate() {
            let text = match self.aligns[i] {
                Align::Left => pad(header, widths[i]),
                Align::Right => pad_left(header, widths[i]),
            };
            out.push_str(&bold(&text));
            if i + 1 < columns {
                out.push_str("  ");
            }
        }
        out.push('\n');
        // Rule
        out.push_str("  ");
        let rule: Vec<String> = widths.iter().map(|w| "─".repeat(*w)).collect();
        out.push_str(&dim(&rule.join("  ")));
        out.push('\n');
        // Rows
        for row in &cells {
            self.render_row(&mut out, row, &widths);
        }
        out
    }

    /// Renders a data row, column by column, without trailing spaces (they
    /// pollute copy-paste and test comparisons).
    fn render_row(&self, out: &mut String, row: &[String], widths: &[usize]) {
        out.push_str("  ");
        let last = widths.len().saturating_sub(1);
        for (i, width) in widths.iter().enumerate() {
            let cell = row.get(i).map(String::as_str).unwrap_or("");
            let text = match self.aligns[i] {
                Align::Left => pad(cell, *width),
                Align::Right => pad_left(cell, *width),
            };
            out.push_str(&text);
            if i < last {
                out.push_str("  ");
            }
        }
        while out.ends_with(' ') {
            out.pop();
        }
        out.push('\n');
    }
}

/// Proportional horizontal bar, for breakdowns.
pub fn bar(value: usize, max: usize, width: usize) -> String {
    if max == 0 || width == 0 {
        return String::new();
    }
    let filled = ((value * width + max / 2) / max).min(width);
    let rest = width - filled;
    // No escape sequence for an empty portion: it would pollute comparisons
    // and redirected output.
    if rest == 0 {
        "█".repeat(filled)
    } else {
        format!("{}{}", "█".repeat(filled), dim(&"·".repeat(rest)))
    }
}

/// Pluralises a noun: `plural(1, "album")` → "1 album".
///
/// Only the two endings the program actually uses are special-cased — `-is`
/// becoming `-es` (analysis → analyses) and the sibilants that take `-es`. A
/// full English pluraliser would be a library; "1 analysiss" is a typo the
/// user reads every time.
/// How long ago a moment was, in one short phrase.
///
/// **Takes the moment, not the age**, and that is the whole reason it exists
/// beside [`ago`]. Ten call sites wrote `ago(now_seconds() - at)` and the
/// eleventh wrote `ago(at)`, which reads perfectly and says "56 years ago" for
/// something that happened a second before — a Unix timestamp is a plausible
/// number of seconds. A signature two callers can read two ways is a trap
/// however well documented, so the arithmetic lives here, once.
///
/// The clock is read here rather than inside [`ago`] so that the part with
/// rules in it stays a pure function of its argument, testable without a clock.
pub fn since(at: u64) -> String {
    ago(aede_core::clock::now_seconds().saturating_sub(at))
}

/// How long an elapsed span is, in one short phrase.
///
/// Coarse on purpose: a history is read for its order, not for its arithmetic,
/// and "3 days ago" is easier to place than a date nobody remembers.
///
/// Takes a **duration in seconds**. Callers holding a moment want [`since`].
pub fn ago(seconds: u64) -> String {
    const MINUTE: u64 = 60;
    const HOUR: u64 = 60 * MINUTE;
    const DAY: u64 = 24 * HOUR;
    match seconds {
        s if s < MINUTE => "just now".into(),
        s if s < HOUR => format!("{} min ago", s / MINUTE),
        s if s < DAY => plural((s / HOUR) as usize, "hour") + " ago",
        s if s < 30 * DAY => plural((s / DAY) as usize, "day") + " ago",
        s if s < 365 * DAY => plural((s / (30 * DAY)) as usize, "month") + " ago",
        s => plural((s / (365 * DAY)) as usize, "year") + " ago",
    }
}

/// A count and its noun, agreeing: `1 track`, `2 tracks`, `3 analyses`.
///
/// **The count is part of the answer**, not a prefix the caller adds. It lives
/// in `aede_core::text` because `doctor` writes sentences too and lives one
/// layer down; this is the name every screen in this program already uses for
/// it, so it stays.
pub fn plural(count: usize, singular: &str) -> String {
    aede_core::text::plural(count, singular)
}

/// Section title.
pub fn section(title: &str) -> String {
    format!("\n{}\n", bold(&cyan(title)))
}

/// Readable percentage.
pub fn percent(ratio: f64) -> String {
    format!("{:.0} %", ratio * 100.0)
}

/// A measured elapsed time, in the largest unit that stays readable.
///
/// Milliseconds below a second, seconds below a minute, minutes beyond: a scan
/// that reports `260604 ms` makes the reader do the division.
pub fn elapsed(ms: u128) -> String {
    if ms < 1_000 {
        return format!("{ms} ms");
    }
    if ms < 60_000 {
        return format!("{:.1} s", ms as f64 / 1000.0);
    }
    let seconds = ms / 1000 + u128::from(ms % 1000 >= 500);
    let (minutes, rest) = (seconds / 60, seconds % 60);
    if minutes < 60 {
        format!("{minutes} min {rest} s")
    } else {
        format!("{} h {} min", minutes / 60, minutes % 60)
    }
}

/// Long duration, in days/hours/minutes — and in seconds below a minute, so a
/// small library does not report "0 min".
pub fn long_duration(ms: u64) -> String {
    // Rounded like `text::format_duration`, so the two never disagree by a
    // second on the same value.
    let total_sec = ms / 1000 + u64::from(ms % 1000 >= 500);
    let total_min = total_sec / 60;
    let days = total_min / 1440;
    let hours = (total_min % 1440) / 60;
    let minutes = total_min % 60;
    if days > 0 {
        format!("{days} d {hours} h {minutes} min")
    } else if hours > 0 {
        format!("{hours} h {minutes} min")
    } else if total_min > 0 {
        format!("{minutes} min {} s", total_sec % 60)
    } else {
        format!("{total_sec} s")
    }
}

#[cfg(test)]
#[path = "ui_tests.rs"]
mod tests;
