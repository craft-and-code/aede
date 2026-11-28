//! Integration tests use fictional encryption keys, never the platform vault.
use aede_desktop_core::{
    Host,
    secret_storage::{Codec, KeyStore},
};
use std::{path::PathBuf, sync::Arc};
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
