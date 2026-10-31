//! Bounded disposable snapshots over the same protected publisher as local presets.
use crate::{DATA_REVISION, Index, MAX_INDEX_BYTES};
use aede_audio::playback::{AutoEqSettings, MAX_AUTOEQ_BYTES};
use aede_presets::DocumentStore;
use serde_json::{Value, json};
/// At most this many prepared profiles survive; eviction never touches named presets.
const MAX_CACHED: usize = 128;
pub(super) struct Cache {
    store: DocumentStore,
    before: Option<String>,
    pub index: Option<String>,
    profiles: Vec<(usize, String)>,
}
impl Cache {
    pub fn load(store: DocumentStore, refresh: bool) -> Result<Self, String> {
        let before = store.read().map_err(|e| format!("AutoEq cache: {e}"))?;
        let mut cache = Self {
            store,
            before,
            index: None,
            profiles: Vec::new(),
        };
        if let Some(text) = cache.before.as_deref() {
            match Self::parse(text) {
                Ok((index, profiles)) => {
                    cache.index = Some(index);
                    cache.profiles = profiles;
                }
                Err(_) if refresh => {}
                Err(e) => {
                    return Err(format!(
                        "AutoEq cache is invalid; refresh the catalogue: {e}"
                    ));
                }
            }
        }
        Ok(cache)
    }
    fn parse(text: &str) -> Result<(String, Vec<(usize, String)>), String> {
        let v: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        if v["version"] != 1 || v["revision"] != DATA_REVISION {
            return Err("Unsupported cache revision.".into());
        }
        let text = v["index"]
            .as_str()
            .filter(|s| s.len() <= MAX_INDEX_BYTES)
            .ok_or("Missing cached index.")?;
        let index = Index::parse(text)?;
        let entries = v["profiles"]
            .as_array()
            .filter(|p| p.len() <= MAX_CACHED)
            .ok_or("Invalid cached profiles.")?;
        let mut profiles = Vec::new();
        for entry in entries {
            let id = entry["id"]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .ok_or("Invalid cached selection.")?;
            index.record(id)?;
            let text = entry["text"]
                .as_str()
                .filter(|s| s.len() <= MAX_AUTOEQ_BYTES)
                .ok_or("Invalid cached profile.")?;
            AutoEqSettings::parse(text)?;
            if profiles.iter().any(|(old, _)| *old == id) {
                return Err("Duplicate cached profile.".into());
            }
            profiles.push((id, text.to_owned()));
        }
        Ok((text.to_owned(), profiles))
    }
    pub fn profile(&self, id: usize) -> Option<&str> {
        self.profiles
            .iter()
            .find(|(old, _)| *old == id)
            .map(|(_, text)| text.as_str())
    }
    pub fn keep_profile(&mut self, id: usize, text: String) {
        self.profiles.retain(|(old, _)| *old != id);
        if self.profiles.len() >= MAX_CACHED {
            self.profiles.remove(0);
        }
        self.profiles.push((id, text));
    }
    pub fn publish(&self) -> Result<(), String> {
        let value = json!({"version":1,"revision":DATA_REVISION,"index":self.index,"profiles":self.profiles.iter().map(|(id,text)|json!({"id":id,"text":text})).collect::<Vec<_>>()});
        self.store
            .replace(self.before.as_deref(), &value.to_string())
            .map_err(|e| format!("AutoEq cache: {e}"))
    }
}
