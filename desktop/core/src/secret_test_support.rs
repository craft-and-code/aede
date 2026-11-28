//! Fictional keys only; no unit fixture uses the real OS credential service.
use crate::{
    Host,
    configuration::{self, Configuration},
    secret_storage::{Codec, KeyStore},
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
struct Key;
impl KeyStore for Key {
    fn key(&self, _: bool) -> Result<[u8; 32], String> {
        Ok([42; 32])
    }
}
pub(crate) fn codec() -> Arc<Codec> {
    Arc::new(Codec::new(Arc::new(Key)))
}
pub(crate) fn host(root: PathBuf, binary: PathBuf) -> Result<Host, String> {
    Host::with_secret_storage(root, binary, codec())
}
pub(crate) fn read(root: &Path) -> Result<Configuration, String> {
    configuration::read(root, &codec())
}
pub(crate) fn save(root: &Path, config: &Configuration) -> Result<(), String> {
    configuration::save(root, config, &codec())
}
