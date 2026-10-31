//! Explicit catalogue I/O and attribution; selected controls still use the shared importer.
use crate::{DATA_REVISION, Index, MAX_INDEX_BYTES, NOTICE, cache::Cache};
use aede_audio::playback::{AutoEqSettings, CorrectionMetadata, MAX_AUTOEQ_BYTES};
use aede_presets::DocumentStore;
use serde_json::Value;
use std::path::PathBuf;
/// The only index URL; query text is never sent to a service.
pub fn index_url() -> String {
    format!(
        "https://raw.githubusercontent.com/jaakkopasanen/AutoEq/{DATA_REVISION}/results/INDEX.md"
    )
}
/// One bounded fetch boundary. Hosts never supply URLs, headers or parser policy.
pub trait Fetch {
    /// Return at most the stated bytes or an error, without automatic retries.
    fn get(&mut self, url: &str, limit: usize) -> Result<Vec<u8>, String>;
}
/// Explicit catalogue selection; construction performs no filesystem/network access.
pub struct Catalogue<F> {
    root: PathBuf,
    fetch: F,
}
impl<F: Fetch> Catalogue<F> {
    /// Choose an isolated cache and transport, including fully offline test/automation scopes.
    pub fn at(root: impl Into<PathBuf>, fetch: F) -> Self {
        Self {
            root: root.into(),
            fetch,
        }
    }
    /// Search a cached immutable index. A cache miss or explicit refresh fetches only the index.
    pub fn search(&mut self, query: &str, offset: usize, refresh: bool) -> Result<Value, String> {
        // Validate user intent before touching a cache or contacting the source.
        crate::index::validate_search(query, offset)?;
        let mut cache = Cache::load(DocumentStore::at(&self.root), refresh)?;
        let cached = cache.index.is_some() && !refresh;
        if !cached {
            let text = self.text(&index_url(), MAX_INDEX_BYTES)?;
            Index::parse(&text)?;
            cache.index = Some(text);
            cache.publish()?;
        }
        let mut result = Index::parse(cache.index.as_deref().ok_or("Missing AutoEq index.")?)?
            .search(query, offset)?;
        result["cached"] = Value::Bool(cached);
        Ok(result)
    }
    /// Download one indexed parametric result. Never accept an arbitrary URL or newer revision.
    pub fn download(&mut self, id: usize, revision: &str) -> Result<Downloaded, String> {
        if revision != DATA_REVISION {
            return Err("AutoEq data revision changed; search again.".into());
        }
        let mut cache = Cache::load(DocumentStore::at(&self.root), false)?;
        let index = Index::parse(
            cache
                .index
                .as_deref()
                .ok_or("Search the AutoEq catalogue before downloading.")?,
        )?;
        let record = index.record(id)?;
        let cached = cache.profile(id).is_some();
        let text = match cache.profile(id) {
            Some(text) => text.to_owned(),
            None => self.text(&record.download_url(), MAX_AUTOEQ_BYTES)?,
        };
        AutoEqSettings::parse(&text)?;
        if !cached {
            cache.keep_profile(id, text.clone());
            cache.publish()?;
        }
        Ok(Downloaded {
            text,
            cached,
            metadata: CorrectionMetadata {
                name: Some(record.name.clone()),
                headphone: Some(record.name.clone()),
                measurement_source: Some(record.provider().to_owned()),
                target: None,
                source_url: Some(record.source_url()),
                data_version: Some(DATA_REVISION.to_owned()),
                notes: std::iter::once(format!("AutoEq index attribution: {}", record.measurement))
                    .chain(std::iter::once(
                        NOTICE.split_whitespace().collect::<Vec<_>>().join(" "),
                    ))
                    .collect(),
            },
        })
    }
    fn text(&mut self, url: &str, limit: usize) -> Result<String, String> {
        let bytes = self.fetch.get(url, limit)?;
        if bytes.len() > limit {
            return Err("AutoEq download exceeded its size limit.".into());
        }
        String::from_utf8(bytes).map_err(|_| "AutoEq download is not UTF-8.".into())
    }
}
/// Prepared text and immutable attribution, without changing playback or a named preset.
pub struct Downloaded {
    /// Bounded source text, checked by the shared AutoEq parser.
    pub text: String,
    /// Original source, data version and copyright notice retained in profile exports.
    pub metadata: CorrectionMetadata,
    /// Whether this selection required no network request.
    pub cached: bool,
}
