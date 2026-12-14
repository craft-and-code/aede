//! Shared unresolved personal-reference inventory for CLI and authenticated clients.
use super::*;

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
) -> std::collections::BTreeSet<EntityRef> {
    let search = label.and_then(text::SearchText::new);
    let tagged = |tags: &std::collections::BTreeSet<String>| {
        label.is_none()
            || search
                .as_ref()
                .is_some_and(|search| tags.iter().any(|tag| search.matches_exactly(tag)))
    };
    data.annotations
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
    let mut rows: std::collections::BTreeMap<EntityRef, WaitingReference> =
        std::collections::BTreeMap::new();
    let selected = unresolved_references(catalog, data, owner, label);
    for reference in selected {
        let row = WaitingReference {
            annotations: data
                .annotations
                .iter()
                .filter(|annotation| annotation.owner == owner && annotation.target == reference)
                .count(),
            plays: data
                .plays
                .iter()
                .filter(|play| play.owner == owner && play.track == reference)
                .count(),
            counts: data
                .counts
                .iter()
                .filter(|count| count.owner == owner && count.track == reference)
                .count(),
            relations: data
                .relation_annotations
                .iter()
                .filter(|annotation| {
                    annotation.owner == owner
                        && (annotation.relation.source == reference
                            || annotation.relation.target == reference)
                })
                .count(),
            playlists: data
                .playlists
                .iter()
                .filter(|playlist| playlist.owner == owner && playlist.tracks.contains(&reference))
                .count(),
            scrobbles: data
                .scrobbles
                .iter()
                .filter(|report| report.owner == owner && report.track == reference)
                .count(),
            client_queues: data
                .client_queues
                .iter()
                .filter(|queue| queue.owner == owner && queue.tracks.contains(&reference))
                .count(),
            reference: reference.clone(),
        };
        rows.insert(reference, row);
    }
    rows.into_values().collect()
}
