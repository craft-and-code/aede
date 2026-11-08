//! Typed duplicate evidence shared by engine hosts; never recommends automatic deletion.
use crate::{
    integrity_sources::{self, File, Selection},
    integrity_store::Store,
    model::Catalog,
};
use std::{borrow::Cow, collections::BTreeMap};
/// Distinct equality scopes must not be merged into one healthy-file verdict.
#[derive(Clone, Copy, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Complete source bytes, including metadata.
    File,
    /// Original integer samples, rate, channel layout, precision and complete frame count.
    Pcm,
    /// Existing identical Chromaprint strings; perceptual hints only.
    Acoustic,
}
/// One group of at least two selected physical catalogue files.
pub struct Group<'a> {
    /// Stable opaque report identity, not a digest accepted for arbitrary file access.
    pub id: String,
    /// Deterministic physical members; clients may page their presentation.
    pub files: Vec<&'a File>,
}
/// Group retained observations without reading source audio or changing any references.
pub fn groups<'a>(
    catalog: &Catalog,
    store: &Store,
    selection: &'a Selection,
    kind: Kind,
) -> Vec<Group<'a>> {
    let mut groups = BTreeMap::<Cow<'_, str>, Vec<&File>>::new();
    match kind {
        Kind::Acoustic => {
            let admitted: BTreeMap<_, _> = selection
                .files
                .iter()
                .map(|f| (f.path.as_str(), f))
                .collect();
            for (key, files) in crate::doctor::acoustic_groups(catalog) {
                let files = files
                    .iter()
                    .filter_map(|f| admitted.get(f.path.as_str()).copied())
                    .collect();
                groups.insert(Cow::Borrowed(key), files);
            }
        }
        Kind::File | Kind::Pcm => {
            for file in &selection.files {
                let observation = store.files.get(&file.path).map(|s| &s.last);
                let key = match kind {
                    Kind::File => observation
                        .and_then(|o| o.digest.as_ref())
                        .map(|d| Cow::Borrowed(d.sha256.as_str())),
                    _ => observation.and_then(|o| o.pcm.as_ref()).map(|p| {
                        Cow::Owned(format!(
                            "{}:{}:{}:{}:{}",
                            p.sample_rate, p.channels, p.bits, p.frames, p.sha256
                        ))
                    }),
                };
                if let Some(key) = key {
                    groups.entry(key).or_default().push(file);
                }
            }
        }
    }
    let scope = match kind {
        Kind::File => "file",
        Kind::Pcm => "pcm",
        Kind::Acoustic => "acoustic",
    };
    groups
        .into_iter()
        .filter(|(_, files)| files.len() > 1)
        .map(|(key, files)| Group {
            id: integrity_sources::key((scope, key.as_ref())),
            files,
        })
        .collect()
}
