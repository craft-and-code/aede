//! Authenticated at-rest encryption with a master key supplied by the OS credential store.
use ring::aead::{self, Aad, LessSafeKey, Nonce, UnboundKey};
use std::sync::Arc;
const MAGIC: &[u8] = b"AEDE-CONSOLE-SECRET-1\n";
/// Maximum envelope overhead beyond a plaintext private-document budget.
pub const OVERHEAD: usize = MAGIC.len() + 12 + 16;

/// Native credential storage supplies an existing key or explicitly creates the first key.
/// A missing key while opening encrypted data must never be silently replaced.
pub trait KeyStore: Send + Sync {
    /// Return exactly 256 secret bits. Implementations must never log or publish these bytes.
    fn key(&self, create: bool) -> Result<[u8; 32], String>;
}
/// Shared encryption policy; the key itself is retained only by the native key provider.
pub struct Codec(Arc<dyn KeyStore>);
impl Codec {
    /// Bind one platform credential provider, without reading or creating a credential yet.
    pub fn new(keys: Arc<dyn KeyStore>) -> Self {
        Self(keys)
    }
    /// Recognize the versioned encrypted envelope before parsing any plaintext JSON.
    pub fn is_sealed(bytes: &[u8]) -> bool {
        bytes.starts_with(MAGIC)
    }
    fn cipher(&self, create: bool) -> Result<LessSafeKey, String> {
        let mut key = self.0.key(create)?;
        let result = UnboundKey::new(&aead::AES_256_GCM, &key)
            .map(LessSafeKey::new)
            .map_err(|_| unavailable());
        key.fill(0);
        result
    }
    /// Check availability without replacing an existing key or interpreting an interrupted file.
    pub(crate) fn require_existing_key(&self) -> Result<(), String> {
        self.cipher(false).map(|_| ())
    }
    /// Encrypt with a fresh OS-random nonce and authenticate the exact owning namespace.
    pub fn seal(&self, purpose: &str, plaintext: &[u8]) -> Result<Vec<u8>, String> {
        let cipher = self.cipher(true)?;
        let mut nonce = [0; 12];
        getrandom::fill(&mut nonce).map_err(|_| unavailable())?;
        let mut payload = plaintext.to_vec();
        cipher
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(purpose.as_bytes()),
                &mut payload,
            )
            .map_err(|_| unavailable())?;
        let mut envelope = Vec::with_capacity(plaintext.len() + OVERHEAD);
        envelope.extend_from_slice(MAGIC);
        envelope.extend_from_slice(&nonce);
        envelope.extend(payload);
        Ok(envelope)
    }
    /// Refuse a missing key, altered bytes, wrong owner/namespace or incompatible envelope.
    pub fn open(&self, purpose: &str, envelope: &[u8]) -> Result<Vec<u8>, String> {
        if !Self::is_sealed(envelope) || envelope.len() < OVERHEAD {
            return Err(unavailable());
        }
        let nonce: [u8; 12] = envelope[MAGIC.len()..MAGIC.len() + 12]
            .try_into()
            .map_err(|_| unavailable())?;
        let mut payload = envelope[MAGIC.len() + 12..].to_vec();
        let plain = self
            .cipher(false)?
            .open_in_place(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(purpose.as_bytes()),
                &mut payload,
            )
            .map_err(|_| unavailable())?;
        Ok(plain.to_vec())
    }
}
/// Generate the first master key only after native exclusive creation has been admitted.
pub fn generate_key() -> Result<[u8; 32], String> {
    let mut key = [0; 32];
    getrandom::fill(&mut key).map_err(|_| unavailable())?;
    Ok(key)
}
/// Stable non-secret native credential selector, independent of account names or tokens.
pub fn namespace(identity: impl AsRef<[u8]>) -> String {
    ring::digest::digest(&ring::digest::SHA256, identity.as_ref())
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
fn unavailable() -> String {
    "Stockage sécurisé indisponible ou données chiffrées illisibles. Les données existantes sont conservées.".into()
}
#[cfg(test)]
#[path = "secret_storage_tests.rs"]
mod tests;
