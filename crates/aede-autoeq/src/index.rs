//! Interpret the upstream Markdown data index, never another application's source.
use crate::{DATA_REVISION, MAX_INDEX_BYTES, PAGE_SIZE};
use serde_json::{Value, json};
use std::collections::BTreeSet;
/// One distinct prepared result, including source/rig/target variants in its label.
#[derive(Clone, Debug)]
pub struct Record {
    /// Stable ordinal inside this pinned index.
    pub id: usize,
    /// Display label supplied by the index.
    pub name: String,
    /// Upstream attribution, including the measurement rig when supplied.
    pub measurement: String,
    segments: Vec<String>,
}
impl Record {
    /// Immutable URL for only this result's parametric file.
    pub fn download_url(&self) -> String {
        let mut parts = self.segments.clone();
        if let Some(last) = parts.last() {
            parts.push(format!("{last} ParametricEQ.txt"));
        }
        format!(
            "https://raw.githubusercontent.com/jaakkopasanen/AutoEq/{DATA_REVISION}/results/{}",
            parts
                .iter()
                .map(|p| encode(p))
                .collect::<Vec<_>>()
                .join("/")
        )
    }
    /// Attributed source document; informational, never followed by the client renderer.
    pub fn source_url(&self) -> String {
        format!(
            "https://github.com/jaakkopasanen/AutoEq/tree/{DATA_REVISION}/results/{}",
            self.segments
                .iter()
                .map(|p| encode(p))
                .collect::<Vec<_>>()
                .join("/")
        )
    }
    /// Measurement provider as explicitly named by the upstream folder.
    pub fn provider(&self) -> &str {
        &self.segments[0]
    }
    /// Presentation contains no invented target: the index may only name a measurement rig.
    pub fn value(&self) -> Value {
        json!({"id":self.id,"name":self.name,"measurement":self.measurement,"provider":self.provider(),"target":null,"source_url":self.source_url()})
    }
}
/// A complete, bounded immutable source index.
pub struct Index {
    records: Vec<Record>,
}
impl Index {
    /// Parse only data links; refuse malformed entries, unsafe paths and ambiguous duplicates.
    pub fn parse(text: &str) -> Result<Self, String> {
        if text.len() > MAX_INDEX_BYTES {
            return Err("AutoEq index exceeds 4 MiB.".into());
        }
        let mut records = Vec::new();
        let mut seen = BTreeSet::new();
        for line in text.lines().filter(|l| l.starts_with("- [")) {
            let (name, link) = line[3..]
                .split_once("](")
                .ok_or("Invalid AutoEq index entry.")?;
            let (href, measurement) = link
                .rsplit_once(") by ")
                .ok_or("Missing AutoEq index attribution.")?;
            let path = href
                .strip_prefix("./")
                .ok_or("AutoEq index must contain relative result links.")?;
            let segments = path.split('/').map(decode).collect::<Result<Vec<_>, _>>()?;
            if !(2..=8).contains(&segments.len())
                || !seen.insert(segments.clone())
                || records.len() >= 20000
            {
                return Err("Invalid or duplicate AutoEq result path.".into());
            }
            for field in [name, measurement] {
                if field.is_empty() || field.len() > 512 || field.chars().any(char::is_control) {
                    return Err("Invalid AutoEq index text.".into());
                }
            }
            let record = Record {
                id: records.len(),
                name: name.to_owned(),
                measurement: measurement.to_owned(),
                segments,
            };
            if record.source_url().len() > 2048 || record.download_url().len() > 4096 {
                return Err("AutoEq result path is too long.".into());
            }
            records.push(record);
        }
        if records.is_empty() {
            return Err("AutoEq index has no prepared results.".into());
        }
        Ok(Self { records })
    }
    /// Resolve a selection inside this exact revision, never a caller-supplied URL or path.
    pub fn record(&self, id: usize) -> Result<&Record, String> {
        self.records
            .get(id)
            .ok_or_else(|| "Unknown AutoEq result; search again.".into())
    }
    /// Local case-insensitive term matching with deterministic pagination; query stays local.
    pub fn search(&self, query: &str, offset: usize) -> Result<Value, String> {
        validate_search(query, offset)?;
        let query = query.to_lowercase();
        let terms = query.split_whitespace().collect::<Vec<_>>();
        let mut matches = self
            .records
            .iter()
            .filter(|r| {
                let haystack = format!("{} {}", r.name, r.measurement).to_lowercase();
                let joined = compact(&haystack);
                terms.iter().all(|term| {
                    let term_joined = compact(term);
                    haystack.contains(term)
                        || (!term_joined.is_empty() && joined.contains(&term_joined))
                })
            })
            .collect::<Vec<_>>();
        matches.sort_by_key(|r| {
            (
                compact(&r.name.to_lowercase()) != compact(&query),
                r.name.to_lowercase(),
                r.id,
            )
        });
        Ok(
            json!({"revision":DATA_REVISION,"query":query,"offset":offset,"page_size":PAGE_SIZE,"total":matches.len(),"records":matches.into_iter().skip(offset).take(PAGE_SIZE).map(Record::value).collect::<Vec<_>>()}),
        )
    }
}
fn compact(value: &str) -> String {
    value.chars().filter(|c| c.is_alphanumeric()).collect()
}
pub(crate) fn validate_search(query: &str, offset: usize) -> Result<(), String> {
    if query.trim().is_empty()
        || query.len() > crate::MAX_QUERY_BYTES
        || query.chars().any(char::is_control)
        || offset > 20000
    {
        return Err("Invalid AutoEq search query or offset.".into());
    }
    Ok(())
}
fn decode(segment: &str) -> Result<String, String> {
    let mut bytes = Vec::new();
    let raw = segment.as_bytes();
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'%' {
            let hex = raw
                .get(i + 1..i + 3)
                .ok_or("Invalid escaped AutoEq path.")?;
            let value = std::str::from_utf8(hex)
                .ok()
                .and_then(|s| u8::from_str_radix(s, 16).ok())
                .ok_or("Invalid escaped AutoEq path.")?;
            bytes.push(value);
            i += 3;
        } else {
            bytes.push(raw[i]);
            i += 1;
        }
    }
    let value = String::from_utf8(bytes).map_err(|_| "AutoEq path is not UTF-8.")?;
    if value.is_empty()
        || value == "."
        || value == ".."
        || value.len() > 512
        || value
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\' | '%' | '?' | '#'))
    {
        return Err("Unsafe AutoEq path segment.".into());
    }
    Ok(value)
}
fn encode(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}
#[cfg(test)]
#[path = "index_tests.rs"]
mod tests;
