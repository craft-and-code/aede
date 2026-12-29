//! Canonical music results and their local track expansion share one matcher.
use super::{CollectionScope, Context};
use crate::{
    model::{EntityKind, Id, Work},
    musicbrainz::id_key,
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

#[derive(Default)]
struct WorkMatch<'a> {
    local: Vec<&'a Work>,
    source_titles: BTreeSet<&'a str>,
    recordings: BTreeSet<Id>,
    source_performances: BTreeSet<Id>,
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
                   alias_matches: bool,
                   track_ids: BTreeSet<Id>,
                   editions: BTreeSet<Id>| {
        let name = search.name_key(title);
        let selector = value.trim();
        let matches_key =
            if reference.kind == EntityKind::Recording && reference.key.starts_with("local:") {
                reference.key == value
            } else {
                reference.key.eq_ignore_ascii_case(selector)
            };
        if name.contains(needle)
            || alias_matches
            || matches_key
            || (!detail.is_empty() && detail.eq_ignore_ascii_case(selector))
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
            let mut works = BTreeMap::<_, WorkMatch<'_>>::new();
            for (recording, key, title, performing) in context.searchable_work_links() {
                let work = works.entry(id_key(key)).or_default();
                if !title.trim().is_empty() {
                    work.source_titles.insert(title);
                }
                work.recordings.insert(recording);
                if performing {
                    work.source_performances.insert(recording);
                }
            }
            for (key, title) in context.searchable_unperformed_works() {
                let work = works.entry(id_key(key)).or_default();
                if !title.trim().is_empty() {
                    work.source_titles.insert(title);
                }
            }
            for work in &catalog.works {
                let row = works.entry(id_key(&work.mbid)).or_default();
                row.local.push(work);
                row.recordings.extend(work.recording_ids.iter().copied());
            }
            for (key, work) in works {
                // A card can open a duplicated local work only when trusted performance
                // evidence independently accounts for all of its local recordings.
                if work.local.len() > 1
                    && (work.source_performances.is_empty()
                        || work.local.iter().any(|local| {
                            local
                                .recording_ids
                                .iter()
                                .any(|id| !work.source_performances.contains(id))
                        }))
                {
                    continue;
                }
                let local_title = match work.local.as_slice() {
                    [local] if !local.title.trim().is_empty() => Some(local.title.as_str()),
                    _ => None,
                };
                let title = local_title
                    .or_else(|| work.source_titles.first().copied())
                    .unwrap_or(key.as_ref());
                let alias_matches = work
                    .source_titles
                    .iter()
                    .any(|title| search.occurs_in(title));
                let tracks = tracks_of(&work.recordings);
                let editions = editions_of(&tracks);
                add(
                    EntityRef::new(EntityKind::Work, key.as_ref()),
                    title,
                    "",
                    alias_matches,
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
                        false,
                        tracks,
                        editions,
                    );
                }
            }
        }
        CollectionScope::ReleaseGroups => {
            let mut identities = BTreeMap::new();
            for group in &catalog.release_groups {
                *identities.entry(id_key(&group.mbid)).or_insert(0usize) += 1;
            }
            for group in &catalog.release_groups {
                if identities[id_key(&group.mbid).as_ref()] != 1 {
                    continue;
                }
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
                    false,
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
