//! Explicit manual membership shared by all selection, playback, export and client adapters.
//! The tagged definition lives in the existing expression field. Older engines refuse its
//! unknown grammar instead of silently evaluating a retained rule or discarding membership.
use crate::{
    model::{Catalog, EntityKind},
    query,
    user::{Collection, EntityRef},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
#[path = "collection_radios.rs"]
mod radio;
pub use radio::{CollectionRadio, validate_uuid as validate_radio_uuid};

/// Versioned storage discriminator, refused as unknown grammar by older engines.
pub const PREFIX: &str = "manual-v1:";
/// Bounded manual membership and playback selection.
pub const MAX_TRACKS: usize = 4096;
/// Complete definition including retained source rule.
pub const MAX_DEFINITION_BYTES: usize = 512 * 1024;
/// One atomic edit may contain this many references; album selectors are capped at 128.
pub const MAX_EDIT_REFERENCES: usize = MAX_TRACKS;

/// A set of original catalogue references, never a positional ID or a playlist order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ManualCollection {
    /// Stable original references, including missing members retained across scans.
    pub tracks: BTreeSet<EntityRef>,
    /// Public directory snapshots; streams are resolved only by a playback adapter.
    pub radios: BTreeMap<String, CollectionRadio>,
    /// Retained smart rule permits an explicit return to automatic updates.
    pub rule: Option<String>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    version: u8,
    tracks: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    radios: Vec<CollectionRadio>,
    rule: Option<String>,
}
impl ManualCollection {
    /// Decode and validate the reserved definition without resolving missing members.
    pub fn decode(expression: &str) -> Result<Self, String> {
        if expression.len() > MAX_DEFINITION_BYTES {
            return Err("Manual collection exceeds its byte budget.".into());
        }
        let text = expression
            .strip_prefix(PREFIX)
            .ok_or("Not a manual collection.")?;
        let doc: Document =
            serde_json::from_str(text).map_err(|_| "Invalid manual collection document.")?;
        if doc.version != 1 || doc.tracks.len() > MAX_TRACKS {
            return Err("Unsupported or oversized manual collection.".into());
        }
        let mut tracks = BTreeSet::new();
        for token in doc.tracks {
            let reference = track_reference(&token)?;
            if !tracks.insert(reference) {
                return Err("Duplicate manual collection member.".into());
            }
        }
        let mut radios = BTreeMap::new();
        for station in doc.radios {
            station.validate()?;
            if radios.insert(station.uuid.clone(), station).is_some() {
                return Err("Duplicate collection radio.".into());
            }
        }
        let result = Self {
            tracks,
            radios,
            rule: doc.rule,
        };
        result.validate()?;
        Ok(result)
    }
    fn validate(&self) -> Result<(), String> {
        if self.tracks.len() + self.radios.len() > MAX_TRACKS {
            return Err("Manual collection exceeds 4096 tracks; nothing was changed.".into());
        }
        for (identity, station) in &self.radios {
            if identity != &station.uuid {
                return Err("Invalid collection radio identity.".into());
            }
            station.validate()?;
        }
        for reference in &self.tracks {
            track_reference(&reference.to_token())?;
        }
        if let Some(rule) = &self.rule {
            validate_smart_rule(rule)?;
        }
        Ok(())
    }
    /// Canonical bounded storage; no client implements this codec.
    pub fn encode(&self) -> Result<String, String> {
        self.validate()?;
        let doc = Document {
            version: 1,
            tracks: self.tracks.iter().map(EntityRef::to_token).collect(),
            radios: self.radios.values().cloned().collect(),
            rule: self.rule.clone(),
        };
        let result = format!(
            "{PREFIX}{}",
            serde_json::to_string(&doc).map_err(|e| e.to_string())?
        );
        if result.len() > MAX_DEFINITION_BYTES {
            return Err("Manual collection exceeds its byte budget.".into());
        }
        Ok(result)
    }
    /// Resolve the complete smart selection once, including attributed/private predicates.
    pub fn freeze(rule: &str, context: &query::Context<'_>) -> Result<Self, String> {
        validate_smart_rule(rule)?;
        let parsed = query::parse(rule).map_err(|e| e.to_string())?;
        if let Some((kind, value)) = query::unknown_values(&parsed, context).into_iter().next() {
            return Err(format!("No {kind} matches {value:?}."));
        }
        let rows = query::run(&parsed, context);
        if rows.len() > MAX_TRACKS {
            return Err("Manual collection exceeds 4096 tracks; nothing was changed.".into());
        }
        let tracks = rows
            .into_iter()
            .map(|id| {
                EntityRef::of(context.catalog, EntityKind::Track, id)
                    .ok_or("Track identity unavailable.".to_string())
            })
            .collect::<Result<_, _>>()?;
        let result = Self {
            tracks,
            radios: BTreeMap::new(),
            rule: Some(rule.to_owned()),
        };
        result.encode()?;
        Ok(result)
    }
    /// Add validated public station snapshots atomically with musical membership.
    pub fn add_radios(&self, stations: &[CollectionRadio]) -> Result<Self, String> {
        let mut next = self.clone();
        if stations.len() > MAX_TRACKS {
            return Err("Too many collection radios.".into());
        }
        for station in stations {
            station.validate()?;
            let mut matching = next
                .radios
                .keys()
                .filter(|uuid| uuid.eq_ignore_ascii_case(&station.uuid));
            let mut snapshot = station.clone();
            if let Some(uuid) = matching.next() {
                if matching.next().is_some() {
                    return Err(
                        "Radio identity has multiple retained snapshots; remove it before adding it again."
                            .into(),
                    );
                }
                snapshot.uuid = uuid.clone();
            }
            next.radios.insert(snapshot.uuid.clone(), snapshot);
        }
        next.encode()?;
        Ok(next)
    }
    /// Snapshot added albums into their current tracks. Removed missing tracks remain addressable.
    /// Validate the entire edit on a clone before publication, retaining unavailable old members.
    pub fn edit(
        &self,
        catalog: &Catalog,
        add: bool,
        references: &[String],
    ) -> Result<Self, String> {
        if references.is_empty() || references.len() > MAX_EDIT_REFERENCES {
            return Err("Select 1 to 4096 track references or up to 128 albums.".into());
        }
        let mut result = self.clone();
        let mut albums = 0;
        for token in references {
            if let Some(uuid) = token.strip_prefix("radio:") {
                if add {
                    return Err("Adding a radio requires its directory snapshot.".into());
                }
                radio::validate_uuid(uuid)?;
                // Legacy documents retain case variants until an explicit removal.
                result
                    .radios
                    .retain(|identity, _| !identity.eq_ignore_ascii_case(uuid));
                continue;
            }
            let reference = EntityRef::parse_token(token)
                .filter(|r| !r.key.is_empty())
                .ok_or("Invalid collection reference.")?;
            let tracks = match reference.kind {
                EntityKind::Track => {
                    track_reference(token)?;
                    if add && reference.resolve(catalog).is_none() {
                        return Err("Track is unavailable; refresh the catalogue.".into());
                    }
                    vec![reference]
                }
                EntityKind::Release => {
                    albums += 1;
                    if albums > 128 {
                        return Err("Select up to 128 albums per edit.".into());
                    }
                    let release = reference
                        .resolve(catalog)
                        .ok_or("Album is unavailable; refresh the catalogue.")?;
                    let rows = catalog
                        .tracks
                        .iter()
                        .filter(|t| t.release_id == Some(release))
                        .map(|t| {
                            EntityRef::of(catalog, EntityKind::Track, t.id)
                                .ok_or("Track identity unavailable.".to_string())
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    if rows.is_empty() {
                        return Err("Album contains no admitted tracks.".into());
                    }
                    rows
                }
                _ => return Err("Manual collections accept albums and tracks only.".into()),
            };
            for track in tracks {
                if add {
                    result.tracks.insert(track);
                } else {
                    result.tracks.remove(&track);
                }
            }
        }
        result.encode()?;
        Ok(result)
    }
}
fn track_reference(token: &str) -> Result<EntityRef, String> {
    EntityRef::parse_token(token)
        .filter(|r| {
            r.kind == EntityKind::Track
                && !r.key.is_empty()
                && r.key.len() <= 4096
                && !r.key.contains('\0')
        })
        .ok_or_else(|| "Invalid manual track reference.".into())
}
impl Collection {
    /// Keep edits ordered against retained backups when the system clock moves backwards.
    pub fn mark_updated(&mut self, now: u64) {
        self.updated_at = self.updated_at.max(self.created_at).max(now);
    }

    /// Opaque optimistic edit token, not authentication or a source-integrity checksum.
    pub fn revision(&self) -> String {
        use md5::{Digest, Md5};
        let mut hash = Md5::new();
        hash.update(self.id.as_bytes());
        hash.update((self.name.len() as u64).to_le_bytes());
        hash.update(self.name.as_bytes());
        hash.update(self.expression.as_bytes());
        format!("{:x}", hash.finalize())
    }
}

/// Prepare one complete definition edit; persistence and optimistic ownership remain with the host.
pub fn edit_definition(
    expression: &str,
    context: &query::Context<'_>,
    action: &str,
    references: &[String],
) -> Result<String, String> {
    match action {
        "freeze" if references.is_empty() => {
            ManualCollection::freeze(expression, context)?.encode()
        }
        "automatic" if references.is_empty() => ManualCollection::decode(expression)?
            .rule
            .ok_or_else(|| "This manual collection has no retained intelligent rule.".into()),
        "add" | "remove" => ManualCollection::decode(expression)?
            .edit(context.catalog, action == "add", references)?
            .encode(),
        _ => Err("Invalid collection content operation.".into()),
    }
}

/// Admit a name supplied by an editor or API selector. Older stored names remain readable.
pub fn validate_name(name: &str) -> Result<(), &'static str> {
    if name.trim().is_empty() || name.len() > 256 {
        return Err("name must contain 1 to 256 bytes");
    }
    Ok(())
}

/// Validate a user-editable intelligent rule without accepting opaque manual membership.
pub fn validate_smart_rule(rule: &str) -> Result<(), String> {
    if rule.trim().is_empty() || rule.len() > 8192 || rule.starts_with(PREFIX) {
        return Err("An intelligent rule must contain 1 to 8192 bytes.".into());
    }
    query::parse(rule).map_err(|e| e.to_string())?;
    Ok(())
}

/// Replace only an intelligent definition; manual membership requires explicit restoration first.
pub fn replace_smart_rule(current: &str, replacement: &str) -> Result<String, String> {
    if current.starts_with(PREFIX) {
        return Err("Restore the original rule before editing a manual collection's rule.".into());
    }
    validate_smart_rule(replacement)?;
    Ok(replacement.to_owned())
}

#[cfg(test)]
#[path = "collections_tests.rs"]
mod tests;

/// Refuse a partial export/playback when an adapter can represent only catalogue audio.
/// Catalogue search may still project a collection onto its musical members explicitly.
pub fn require_catalogue_only(expression: &str) -> Result<(), String> {
    if expression.starts_with(PREFIX) && !ManualCollection::decode(expression)?.radios.is_empty() {
        return Err("This collection contains live radios; use a compatible mixed player. File copies and M3U exports cannot represent them.".into());
    }
    Ok(())
}
