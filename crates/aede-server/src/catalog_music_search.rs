//! Title and identity search over the same retained entities as the music cards.
use super::*;

pub(crate) const KINDS: [&str; 3] = ["works", "recordings", "release_groups"];

pub(crate) fn items(catalog: &Catalog, sources: &Sources, kind: &str, query: &str) -> Vec<Value> {
    let needle = aede_core::text::normalize(query);
    if needle.trim().is_empty() {
        return Vec::new();
    }
    let mut matches = Vec::new();
    let mut add = |reference: EntityRef, title: &str, detail: &str| {
        let name = aede_core::text::normalize(title);
        if name.contains(&needle)
            || reference.key.eq_ignore_ascii_case(query.trim())
            || (!detail.is_empty() && detail.eq_ignore_ascii_case(query.trim()))
        {
            matches.push((
                name != needle,
                name,
                reference.to_token(),
                title.to_owned(),
                detail.to_owned(),
            ));
        }
    };
    match kind {
        "works" => {
            let links = sources.work_links(catalog);
            let family = sources.work_parent_links(catalog);
            let mut titles = work_titles(catalog, &links);
            for link in family.iter().filter(|link| link.trusted) {
                titles.entry(&link.child_mbid).or_insert(&link.child_title);
                titles
                    .entry(&link.parent.mbid)
                    .or_insert(&link.parent.title);
            }
            for (key, title) in titles {
                add(EntityRef::new(EntityKind::Work, key), title, "");
            }
        }
        "recordings" => {
            for recording in &catalog.recordings {
                if let Some(reference) = EntityRef::of(catalog, EntityKind::Recording, recording.id)
                {
                    add(
                        reference,
                        &recording.title,
                        recording.isrc.as_deref().unwrap_or_default(),
                    );
                }
            }
        }
        "release_groups" => {
            for group in &catalog.release_groups {
                add(
                    EntityRef::new(EntityKind::ReleaseGroup, &group.mbid),
                    &group.title,
                    "",
                );
            }
        }
        _ => {}
    }
    matches.sort_unstable();
    matches.into_iter().map(|(_, _, reference, title, detail)| {
        json!({"reference":reference,"title":title,"detail":detail,"release":null})
    }).collect()
}
