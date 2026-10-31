//! Explicit prepared-correction discovery; playback/DSP remain network-independent.
mod cache;
mod catalogue;
mod editor;
mod index;
#[cfg(feature = "network")]
mod network;
mod system;
pub use catalogue::{Catalogue, Downloaded, Fetch};
pub use editor::editor_reply;
pub use index::{Index, Record};
pub use system::shared;
/// Reviewed upstream data snapshot. No ordinary operation follows a moving branch.
pub const DATA_REVISION: &str = "7ae0f56d53074872b028649617a22bbb4232feb7";
/// Largest pinned index in UTF-8 bytes.
pub const MAX_INDEX_BYTES: usize = 4 * 1024 * 1024;
/// Maximum returned page; the complete count remains available.
pub const PAGE_SIZE: usize = 50;
/// Maximum search input in UTF-8 bytes.
pub const MAX_QUERY_BYTES: usize = 200;
/// Source attribution retained in downloaded profile exports.
pub const NOTICE: &str = include_str!("../AUTOEQ-NOTICE.txt");

#[cfg(test)]
mod test_support;
#[cfg(test)]
#[path = "catalogue_tests.rs"]
mod tests;
