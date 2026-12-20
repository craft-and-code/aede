//! Canonical music results and their local track expansion share one matcher.
use super::{CollectionScope, Context};
use crate::{
    model::{EntityKind, Id},
    text,
    user::{EntityRef, ReferenceIndex},
};
use std::collections::{BTreeMap, BTreeSet};

/// One identified entity, independent of page boundaries and client presentation.
pub struct MusicalMatch {
    /// Exact entity reference.
    pub reference: EntityRef,
    /// Canonical title.
    pub title: String,
    /// Optional identifying detail, currently ISRC for a recording.
    pub detail: String,
    /// An already linked visible edition, preferring a known cover.
    pub release: Option<EntityRef>,
    pub(super) track_ids: BTreeSet<Id>,
}

/// Search only retained canonical identities and trusted relationships, without network access.
pub fn musical(context: &Context<'_>, value: &str, scope: CollectionScope) -> Vec<MusicalMatch> {
    let catalog = context.catalog;
    let Some(search) = text::SearchText::new(value) else {
        return Vec::new();
    };
    let needle = search.needle();
    let mut matches = Vec::new();
    let mut add = |reference: EntityRef,
                   title: &str,
                   detail: &str,
                   track_ids: BTreeSet<Id>,
                   editions: BTreeSet<Id>| {
        let name = search.name_key(title);
        if name.contains(needle)
            || reference.key.eq_ignore_ascii_case(value.trim())
            || (!detail.is_empty() && detail.eq_ignore_ascii_case(value.trim()))
        {
            let release = editions
                .into_iter()
                .filter_map(|id| catalog.release(id))
                .min_by_key(|release| (release.cover_path.is_none(), release.id))
                .and_then(|release| EntityRef::of(catalog, EntityKind::Release, release.id));
            matches.push((
                name != needle,
                name.into_owned(),
                reference.to_token(),
                MusicalMatch {
                    reference,
                    title: title.into(),
                    detail: detail.into(),
                    release,
                    track_ids,
                },
            ));
        }
    };
    let tracks_of = |recordings: &BTreeSet<Id>| -> BTreeSet<Id> {
        recordings
            .iter()
            .flat_map(|id| catalog.tracks_of_recording(*id))
            .collect()
    };
    let editions_of = |tracks: &BTreeSet<Id>| -> BTreeSet<Id> {
        tracks
            .iter()
            .filter_map(|id| catalog.track(*id)?.release_id)
            .collect()
    };
    match scope {
        CollectionScope::Works => {
            let mut works: BTreeMap<&str, (&str, BTreeSet<Id>)> = BTreeMap::new();
            for (recording, key, title) in context.searchable_work_links() {
                works
                    .entry(key)
                    .or_insert_with(|| (title, BTreeSet::new()))
                    .1
                    .insert(recording);
            }
            for work in &catalog.works {
                let row = works.entry(&work.mbid).or_default();
                row.0 = &work.title;
                row.1.extend(work.recording_ids.iter().copied());
            }
            for (key, (title, recordings)) in works {
                let tracks = tracks_of(&recordings);
                let editions = editions_of(&tracks);
                add(
                    EntityRef::new(EntityKind::Work, key),
                    title,
                    "",
                    tracks,
                    editions,
                );
            }
        }
        CollectionScope::Recordings => {
            let references = ReferenceIndex::new(catalog, BTreeSet::from([EntityKind::Recording]));
            for recording in &catalog.recordings {
                if let Some(reference) =
                    EntityRef::recording_with(catalog, recording.id, |target| {
                        references.resolve(target)
                    })
                {
                    let tracks = tracks_of(&BTreeSet::from([recording.id]));
                    let editions = editions_of(&tracks);
                    add(
                        reference,
                        &recording.title,
                        recording.isrc.as_deref().unwrap_or_default(),
                        tracks,
                        editions,
                    );
                }
            }
        }
        CollectionScope::ReleaseGroups => {
            for group in &catalog.release_groups {
                let editions: BTreeSet<_> = group.release_ids.iter().copied().collect();
                let tracks = editions
                    .iter()
                    .filter_map(|id| catalog.release(*id))
                    .flat_map(|release| release.track_ids.iter().copied())
                    .collect();
                add(
                    EntityRef::new(EntityKind::ReleaseGroup, &group.mbid),
                    &group.title,
                    "",
                    tracks,
                    editions,
                );
            }
        }
        _ => {}
    }
    matches.sort_unstable_by(|a, b| (&a.0, &a.1, &a.2).cmp(&(&b.0, &b.1, &b.2)));
    matches.into_iter().map(|(_, _, _, row)| row).collect()
}
