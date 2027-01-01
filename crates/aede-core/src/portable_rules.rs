//! Versioned, portable human decisions. Audio and fetched metadata stay separate.
use crate::{
    json::Json,
    sources::{self, Sources},
    user::{self, UserData},
};
/// Export only reproducible choices, never history or interface preferences.
pub fn to_json(personal: &UserData, evidence: &Sources) -> Json {
    let portable = portable_user(personal);
    let sources = Sources {
        records: evidence
            .records
            .iter()
            .filter(|r| aede_rules::portable_source(&r.source))
            .cloned()
            .collect(),
        reviews: evidence.reviews.clone(),
        credit_exclusions: evidence.credit_exclusions.clone(),
    };
    let mut root = Json::obj();
    root.set("format", "aede-rules".into());
    root.set("format_version", 1u32.into());
    root.set("exported_at", crate::clock::now_seconds().into());
    root.set("user", user::to_json(&portable));
    root.set("sources", sources::to_json(&sources));
    root
}
fn portable_user(data: &UserData) -> UserData {
    UserData {
        relation_annotations: data.relation_annotations.clone(),
        collections: data.collections.clone(),
        set_aside: data.set_aside.clone(),
        same_artist: data.same_artist.clone(),
        ..Default::default()
    }
}
/// Validate the entire bundle before applying either store, including fields added by newer versions.
pub fn parse(root: &Json) -> Result<(UserData, Sources), String> {
    if root.field_str("format").as_deref() != Some("aede-rules") {
        return Err("this is not an Aède rules bundle".into());
    }
    if root.field_u32("format_version") != Some(1) {
        return Err("rules format version is not supported; expected 1".into());
    }
    let personal = user::from_json(
        root.get("user")
            .ok_or("rules bundle has no user document")?,
    )
    .map_err(|e| e.to_string())?;
    let sources = sources::from_json(
        root.get("sources")
            .ok_or("rules bundle has no sources document")?,
    )
    .map_err(|e| e.to_string())?;
    if user::to_json(&personal).to_string_compact()
        != user::to_json(&portable_user(&personal)).to_string_compact()
    {
        return Err("a rules bundle may contain relation notes, collections, set-aside releases, and artist filing rules; use notes or backup for other personal data".into());
    }
    if sources
        .records
        .iter()
        .any(|r| !aede_rules::portable_source(&r.source))
    {
        return Err("a rules bundle may contain only manual source records; use sources --import for external evidence".into());
    }
    Ok((personal, sources))
}
/// Merge attributed source records and preserve their explicit review/exclusion decisions.
pub fn merge_sources(held: &mut Sources, incoming: Sources) -> (usize, usize, usize) {
    use crate::sources::{Confidence, Facts};

    let (mut added, mut updated) = (0, 0);
    let decisions = incoming.reviews.len() + incoming.credit_exclusions.len();
    for record in incoming.records {
        // An untouched template row has no observation to add or replace.
        let empty_template_row = record.source_id.is_none()
            && record.confidence == Confidence::Identified
            && match &record.facts {
                Facts::Artist(facts) => *facts == Default::default(),
                Facts::Release(facts) => *facts == Default::default(),
                _ => false,
            };
        if empty_template_row {
            continue;
        }
        if held.set(record) {
            updated += 1;
        } else {
            added += 1;
        }
    }
    for review in incoming.reviews {
        held.set_review(review);
    }
    for decision in incoming.credit_exclusions {
        held.exclude_credit(decision.relation, decision.excluded_at);
    }
    (added, updated, decisions)
}

/// Stage both merged stores before publishing either replacement.
/// The caller holds the data-directory writer lock. Each rename is independent.
pub fn save(
    data_dir: &std::path::Path,
    personal: &UserData,
    evidence: &Sources,
) -> Result<(), crate::store::StoreError> {
    let personal = user::stage(personal, &user::user_path(data_dir))?;
    let sources = sources::stage(evidence, &sources::sources_path(data_dir))?;
    personal.publish().map_err(std::io::Error::other)?;
    sources.publish().map_err(std::io::Error::other)?;
    Ok(())
}
/// Restrict portable private choices to one authenticated owner. Shared source decisions remain shared.
pub fn for_owner(data: &UserData, owner: &str) -> UserData {
    let mut scoped = portable_user(data);
    scoped.collections.retain(|r| r.owner == owner);
    scoped.relation_annotations.retain(|r| r.owner == owner);
    scoped.set_aside.retain(|r| r.owner == owner);
    scoped.same_artist.retain(|r| r.owner == user::LOCAL_USER);
    scoped
}
/// Rebind imported personal choices to the authenticated recipient rather than trusting file-supplied owners.
pub fn reown(data: &mut UserData, owner: &str) {
    for r in &mut data.collections {
        r.owner = owner.into();
    }
    for r in &mut data.relation_annotations {
        r.owner = owner.into();
    }
    for r in &mut data.set_aside {
        r.owner = owner.into();
    }
    for r in &mut data.same_artist {
        r.owner = owner.into();
    }
}

/// Blank keyed artist/edition records for the existing catalogue, suitable for explicit manual enrichment.
pub fn source_template(
    catalog: &crate::model::Catalog,
    source: &str,
    wanted: &[String],
) -> Sources {
    use crate::{
        model::EntityKind,
        sources::{Confidence, Facts, SourceRecord},
        user::EntityRef,
    };
    let queries: Vec<_> = wanted
        .iter()
        .filter_map(|name| crate::text::SearchText::new(name))
        .collect();
    let matches =
        |name: &str| wanted.is_empty() || queries.iter().any(|query| query.occurs_in(name));
    let mut out = Sources::default();
    let now = crate::clock::now_seconds();
    for (kind, id, name) in catalog
        .artists
        .iter()
        .map(|a| (EntityKind::Artist, a.id, a.name.as_str()))
        .chain(
            catalog
                .releases
                .iter()
                .map(|r| (EntityKind::Release, r.id, r.title.as_str())),
        )
    {
        if matches(name)
            && let Some(entity) = EntityRef::of(catalog, kind, id)
        {
            out.set(SourceRecord {
                key: entity.key,
                source: source.into(),
                source_id: None,
                fetched_at: now,
                confidence: Confidence::Identified,
                facts: if kind == EntityKind::Artist {
                    Facts::Artist(Default::default())
                } else {
                    Facts::Release(Default::default())
                },
            });
        }
    }
    out
}

#[cfg(test)]
#[path = "portable_rules_tests.rs"]
mod tests;
