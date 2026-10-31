//! Owned transport fixtures and isolated caches; no external service is contacted by tests.
use crate::Fetch;
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};
pub const INDEX: &str =
    "- [Sennheiser HD 650](./oratory1990/over-ear/Sennheiser%20HD%20650) by oratory1990\n";
// Fictional prepared controls in the independently verified upstream text format.
pub const TEXT: &str = "Preamp: -5 dB\nFilter 1: ON PK Fc 900 Hz Gain 3 dB Q 1.25";
#[derive(Clone, Default)]
pub struct Requests(pub Arc<Mutex<Vec<String>>>);
pub struct Mock {
    pub requests: Requests,
    pub fail: bool,
    pub index: Vec<u8>,
    pub profile: Vec<u8>,
}
impl Default for Mock {
    fn default() -> Self {
        Self {
            requests: Requests::default(),
            fail: false,
            index: INDEX.as_bytes().to_vec(),
            profile: TEXT.as_bytes().to_vec(),
        }
    }
}
impl Fetch for Mock {
    fn get(&mut self, url: &str, _limit: usize) -> Result<Vec<u8>, String> {
        self.requests.0.lock().unwrap().push(url.to_owned());
        if self.fail {
            return Err("Fixture network unavailable.".into());
        }
        Ok(if url.ends_with("INDEX.md") {
            self.index.clone()
        } else {
            self.profile.clone()
        })
    }
}
pub struct Temp(pub PathBuf);
impl Temp {
    pub fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "aede-autoeq-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
