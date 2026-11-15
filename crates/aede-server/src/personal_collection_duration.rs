/// A known empty match is zero; missing durations, invalid legacy rules and overflow remain unknown.
pub(super) struct Summary {
    pub(super) duration_ms: Option<u64>,
    pub(super) track_count: usize,
    pub(super) album_count: usize,
    pub(super) release_refs: Vec<String>,
    pub(super) listen_later: Option<Vec<String>>,
}
pub(super) fn summary(
    context: &aede_core::query::Context<'_>,
    expression: &str,
    selection: &aede_core::user::AlbumSelection,
) -> Option<Summary> {
    let parsed = aede_core::query::parse(expression).ok()?;
    let tracks = aede_core::query::run(&parsed, context);
    let duration_ms = tracks.iter().try_fold(0u64, |total, id| {
        total.checked_add(context.catalog.track(*id)?.duration_ms?)
    });
    let releases: std::collections::BTreeSet<_> = tracks
        .iter()
        .filter_map(|id| context.catalog.track(*id)?.release_id)
        .collect();
    Some(Summary {
        duration_ms,
        track_count: tracks.len(),
        album_count: releases.len(),
        listen_later: aede_core::listen_later::collection_targets(
            context.catalog,
            &tracks,
            selection,
        )
        .map(|refs| {
            refs.iter()
                .map(aede_core::user::EntityRef::to_token)
                .collect()
        }),
        release_refs: releases
            .iter()
            .take(4)
            .filter_map(|id| {
                aede_core::user::EntityRef::of(
                    context.catalog,
                    aede_core::model::EntityKind::Release,
                    *id,
                )
            })
            .map(|r| r.to_token())
            .collect(),
    })
}
#[cfg(test)]
fn duration(context: &aede_core::query::Context<'_>, expression: &str) -> Option<u64> {
    let selection = aede_core::user::AlbumSelection::new(context.data, context.owner);
    summary(context, expression, &selection)?.duration_ms
}
#[cfg(test)]
#[path = "personal_collection_duration_tests.rs"]
mod tests;
