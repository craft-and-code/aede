//! HTTP parameter rules shared by local catalogue servers.
#![forbid(unsafe_code)]

pub const MAX_SEARCH_TEXT_BYTES: usize = 2048;
pub const MAX_REFERENCE_BYTES: usize = 16 * 1024;
pub const DEFAULT_LIMIT: usize = 50;
pub const MAX_LIMIT: usize = 200;

pub fn bounded_text(value: &str, field: &str, maximum: usize) -> Result<(), String> {
    if value.len() > maximum {
        return Err(format!("{field} must be at most {maximum} bytes"));
    }
    Ok(())
}

pub fn decimal(value: &str, field: &str) -> Result<usize, String> {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(format!("{field} must be a non-negative decimal integer"));
    }
    value.parse().map_err(|_| format!("{field} is too large"))
}

pub fn descending(order: Option<&str>) -> Result<bool, &'static str> {
    match order.unwrap_or("asc") {
        "asc" => Ok(false),
        "desc" => Ok(true),
        _ => Err("order must be asc or desc"),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Window {
    pub offset: usize,
    pub limit: usize,
}

impl Window {
    pub fn parse(offset: Option<&str>, limit: Option<&str>) -> Result<Self, String> {
        let offset = offset
            .map(|v| decimal(v, "offset"))
            .transpose()?
            .unwrap_or(0);
        let limit = limit
            .map(|v| decimal(v, "limit"))
            .transpose()?
            .unwrap_or(DEFAULT_LIMIT);
        Self::new(offset, limit)
    }

    pub fn new(offset: usize, limit: usize) -> Result<Self, String> {
        if !(1..=MAX_LIMIT).contains(&limit) {
            return Err(format!("limit must be between 1 and {MAX_LIMIT}"));
        }
        Ok(Self { offset, limit })
    }

    pub fn select<T>(self, rows: Vec<T>) -> Vec<T> {
        rows.into_iter()
            .skip(self.offset)
            .take(self.limit)
            .collect()
    }
}

#[cfg(test)]
#[path = "query_tests.rs"]
mod tests;
