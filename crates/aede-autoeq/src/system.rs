//! System composition is separate from the network-independent catalogue and profile policies.
use crate::{Catalogue, Fetch};
#[cfg(not(feature = "network"))]
pub(super) struct Offline;
#[cfg(not(feature = "network"))]
impl Fetch for Offline {
    fn get(&mut self, _url: &str, _limit: usize) -> Result<Vec<u8>, String> {
        Err("AutoEq network support is disabled; cached data remains available.".into())
    }
}
/// Shared cache for the OS user; construction happens only on explicit catalogue intent.
pub fn shared() -> Result<Catalogue<impl Fetch>, String> {
    #[cfg(feature = "network")]
    let fetch = crate::network::Network::new();
    #[cfg(not(feature = "network"))]
    let fetch = Offline;
    Ok(Catalogue::at(
        aede_presets::default_directory()?.join("autoeq-cache"),
        fetch,
    ))
}
