//! Shared unresolved personal-reference inventory for CLI and authenticated clients.
use super::{BTreeMap, BTreeSet, Catalog, EntityRef, UserData, text};

/// One unresolved reference, with one owner's records counted together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitingReference {
    /// Exact unresolved reference.
    pub reference: EntityRef,
    /// Number of retained annotations using this reference.
    pub annotations: usize,
    /// Number of retained plays using this reference.
    pub plays: usize,
    /// Number of retained counts using this reference.
    pub counts: usize,
    /// Number of retained relations using this reference.
    pub relations: usize,
    /// Number of retained playlists using this reference.
    pub playlists: usize,
    /// Number of retained scrobbles using this reference.
    pub scrobbles: usize,
    /// Number of retained client queues using this reference.
    pub client_queues: usize,
}

pub(super) fn unresolved_references(
    catalog: &Catalog,
    data: &UserData,
    owner: &str,
    label: Option<&str>,
) -> BTreeSet<EntityRef> {
    let search = label.and_then(text::SearchText::new);
    let tagged = |tags: &BTreeSet<String>| {
        label.is_none()
            || search
                .as_ref()
                .is_some_and(|search| tags.iter().any(|tag| search.matches_exactly(tag)))
    };
    let references: BTreeSet<&EntityRef> = data
        .annotations
        .iter()
        .filter(|annotation| annotation.owner == owner && tagged(&annotation.tags))
        .map(|annotation| &annotation.target)
        .chain(
            data.relation_annotations
                .iter()
                .filter(|annotation| annotation.owner == owner && tagged(&annotation.tags))
                .flat_map(|annotation| [&annotation.relation.source, &annotation.relation.target]),
        )
        .chain(
            data.plays
                .iter()
                .filter(|play| play.owner == owner && label.is_none())
                .map(|play| &play.track),
        )
        .chain(
            data.counts
                .iter()
                .filter(|count| count.owner == owner && label.is_none())
                .map(|count| &count.track),
        )
        .chain(
            data.playlists
                .iter()
                .filter(|playlist| playlist.owner == owner && label.is_none())
                .flat_map(|playlist| &playlist.tracks),
        )
        .chain(
            data.scrobbles
                .iter()
                .filter(|report| report.owner == owner && label.is_none())
                .map(|report| &report.track),
        )
        .chain(
            data.client_queues
                .iter()
                .filter(|queue| queue.owner == owner && label.is_none())
                .flat_map(|queue| &queue.tracks),
        )
        .collect();
    references
        .into_iter()
        .filter(|reference| reference.resolve(catalog).is_none())
        .cloned()
        .collect()
}

/// List unresolved references without discarding any owner-private records.
pub fn waiting_references(
    catalog: &Catalog,
    data: &UserData,
    owner: &str,
    label: Option<&str>,
) -> Vec<WaitingReference> {
    let selected = unresolved_references(catalog, data, owner, label);
    if selected.is_empty() {
        return Vec::new();
    }
    let mut rows: BTreeMap<_, _> = selected
        .iter()
        .map(|reference| {
            (
                reference,
                WaitingReference {
                    reference: reference.clone(),
                    annotations: 0,
                    plays: 0,
                    counts: 0,
                    relations: 0,
                    playlists: 0,
                    scrobbles: 0,
                    client_queues: 0,
                },
            )
        })
        .collect();

    // Tags select the references to display. The counts still describe all
    // of this owner's records that would be affected by a reattachment.
    let mut count = |reference: &EntityRef, increment: fn(&mut WaitingReference)| {
        if let Some(row) = rows.get_mut(reference) {
            increment(row);
        }
    };
    for note in data.annotations.iter().filter(|row| row.owner == owner) {
        count(&note.target, |row| row.annotations += 1);
    }
    for play in data.plays.iter().filter(|row| row.owner == owner) {
        count(&play.track, |row| row.plays += 1);
    }
    for total in data.counts.iter().filter(|row| row.owner == owner) {
        count(&total.track, |row| row.counts += 1);
    }
    for report in data.scrobbles.iter().filter(|row| row.owner == owner) {
        count(&report.track, |row| row.scrobbles += 1);
    }
    for note in data
        .relation_annotations
        .iter()
        .filter(|row| row.owner == owner)
    {
        let relation = &note.relation;
        count(&relation.source, |row| row.relations += 1);
        if relation.source != relation.target {
            count(&relation.target, |row| row.relations += 1);
        }
    }
    for playlist in data.playlists.iter().filter(|row| row.owner == owner) {
        for track in playlist.tracks.iter().collect::<BTreeSet<_>>() {
            count(track, |row| row.playlists += 1);
        }
    }
    for queue in data.client_queues.iter().filter(|row| row.owner == owner) {
        for track in queue.tracks.iter().collect::<BTreeSet<_>>() {
            count(track, |row| row.client_queues += 1);
        }
    }
    rows.into_values().collect()
}
