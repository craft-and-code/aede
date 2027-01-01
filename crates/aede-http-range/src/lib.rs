//! HTTP selection of bytes from an immutable representation.
#![forbid(unsafe_code)]
use http::{HeaderMap, header};

/// A validated selection within one unchanged original file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ByteRange {
    /// First included byte in the unchanged original.
    pub start: u64,
    /// Number of included bytes, bounded by the original size.
    pub length: u64,
    /// Whether this selection requires an HTTP 206 response.
    pub partial: bool,
}

/// Select a single HTTP byte range; `None` means an unsatisfiable range.
///
/// Without a published strong validator, If-Range selects the whole file.
/// Duplicate Range or If-Range headers are errors rather than guessed ranges.
/// The caller maps those errors to its protocol and implements HEAD separately.
pub fn requested_range(headers: &HeaderMap, size: u64) -> Result<Option<ByteRange>, &'static str> {
    select(headers, size, None)
}

/// As [`requested_range`], with a strong, quoted entity tag for these exact bytes.
/// A weak, stale or date-based If-Range selects the complete representation.
pub fn with_validator(
    headers: &HeaderMap,
    size: u64,
    etag: &str,
) -> Result<Option<ByteRange>, &'static str> {
    let strong = etag
        .strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .filter(|v| v.bytes().all(|b| b == b'!' || (b'#'..=b'~').contains(&b)))
        .map(|_| etag);
    select(headers, size, strong)
}

fn select(
    headers: &HeaderMap,
    size: u64,
    strong: Option<&str>,
) -> Result<Option<ByteRange>, &'static str> {
    let mut ranges = headers.get_all(header::RANGE).iter();
    let range = ranges.next();
    if ranges.next().is_some() {
        return Err("Only one Range header is supported");
    }
    let mut conditions = headers.get_all(header::IF_RANGE).iter();
    let condition = conditions.next();
    if conditions.next().is_some() {
        return Err("Only one If-Range header is supported");
    }
    let stale = condition
        .is_some_and(|value| !strong.is_some_and(|tag| value.as_bytes() == tag.as_bytes()));
    if stale || range.is_none() {
        return Ok(Some(ByteRange {
            start: 0,
            length: size,
            partial: false,
        }));
    }
    let value = range.and_then(|range| range.to_str().ok()).unwrap_or("");
    Ok(parse_range(value, size))
}

fn parse_range(value: &str, size: u64) -> Option<ByteRange> {
    let (unit, value) = value.split_once('=')?;
    if !unit.eq_ignore_ascii_case("bytes") {
        return None;
    }
    let (start, end) = value.split_once('-')?;
    if size == 0 || value.contains(',') {
        return None;
    }
    let decimal = |value: &str| {
        (!value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()))
            .then(|| value.parse::<u64>().ok())
            .flatten()
    };
    let (start, end) = if start.is_empty() {
        let suffix = decimal(end)?.min(size);
        if suffix == 0 {
            return None;
        }
        (size - suffix, size - 1)
    } else {
        let start = decimal(start)?;
        if start >= size {
            return None;
        }
        let end = if end.is_empty() {
            size - 1
        } else {
            decimal(end)?.min(size - 1)
        };
        if end < start {
            return None;
        }
        (start, end)
    };
    Some(ByteRange {
        start,
        length: end.checked_sub(start)?.checked_add(1)?,
        partial: true,
    })
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
