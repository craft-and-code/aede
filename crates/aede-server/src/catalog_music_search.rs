//! Wire projection of the shared canonical music search and collection matcher.
use super::*;

pub(crate) const KINDS: [&str; 3] = ["works", "recordings", "release_groups"];

pub(crate) fn scope(kind: &str) -> Option<aede_core::search::CollectionScope> {
    use aede_core::search::CollectionScope;
    match kind {
        "works" => Some(CollectionScope::Works),
        "recordings" => Some(CollectionScope::Recordings),
        "release_groups" => Some(CollectionScope::ReleaseGroups),
        _ => None,
    }
}

pub(crate) fn items(
    context: &aede_core::query::Context<'_>,
    kind: &str,
    query: &str,
) -> Vec<Value> {
    scope(kind)
        .map(|scope| aede_core::search::musical(context, query, scope))
        .unwrap_or_default()
        .into_iter()
        .map(|row| {
            json!({"reference":row.reference.to_token(),"title":row.title,"detail":row.detail,
                "release":row.release.map(|release| release.to_token())})
        })
        .collect()
}

#[cfg(test)]
#[path = "catalog_music_search_tests.rs"]
mod tests;
