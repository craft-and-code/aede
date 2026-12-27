//! Shared sourced-credit corrections; source audio and local tag truth remain untouched.

use crate::graph::{self, RelationRef};
use crate::model::{Catalog, EntityKind, Id};
use crate::sources::{
    self, Confidence, CreditLink, Facts, ReleaseFacts, SourceRecord, TrackFacts, WorkLink,
};
use crate::user::EntityRef;
use crate::{clock, text};

const MANUAL: &str = "manual";

/// Accept an optional UUID or MusicBrainz artist page, without making an online identity claim.
pub fn artist_mbid(input: &str) -> Result<String, String> {
    let input = input.trim();
    let id = input
        .strip_prefix("https://musicbrainz.org/artist/")
        .or_else(|| input.strip_prefix("http://musicbrainz.org/artist/"))
        .map(|id| id.trim_end_matches('/'))
        .unwrap_or(input);
    if input.is_empty() || crate::musicbrainz::valid_id(id) {
        Ok(id.to_ascii_lowercase())
    } else {
        Err("expected an artist MusicBrainz UUID or artist page URL".into())
    }
}

enum Scope {
    Recording(Id),
    Work {
        recording_id: Id,
        mbid: String,
        title: String,
    },
    Edition(Id),
}

/// Add one attributed credit with the same musical-scope and duplicate guards for CLI and HTTP.
pub fn add(
    catalog: &Catalog,
    held: &mut sources::Sources,
    token: &str,
    artist_name: &str,
    artist_mbid: &str,
    role: &str,
    instrument: Option<&str>,
) -> Result<String, String> {
    let artist_name = artist_name.trim();
    let artist_mbid = self::artist_mbid(artist_mbid)?;
    let role = role.trim().to_ascii_lowercase().replace([' ', '-'], "_");
    let instrument = instrument.map(str::trim).filter(|value| !value.is_empty());
    if artist_name.is_empty() {
        return Err("--artist names the person to credit".into());
    }
    if role.is_empty() {
        return Err("--role names what they did".into());
    }
    let scope = resolve_scope(catalog, held, token)?;
    let (target, entity) = match &scope {
        Scope::Recording(id) => {
            let mut reference = EntityRef::of(catalog, EntityKind::Recording, *id)
                .ok_or("recording has no stable reference")?;
            reference.key = crate::musicbrainz::id_key(&reference.key).into_owned();
            (reference, representative_track(catalog, *id)?)
        }
        Scope::Work {
            recording_id, mbid, ..
        } => (
            EntityRef::new(
                EntityKind::Work,
                crate::musicbrainz::id_key(mbid).into_owned(),
            ),
            representative_track(catalog, *recording_id)?,
        ),
        Scope::Edition(id) => (
            EntityRef::of(catalog, EntityKind::Release, *id)
                .ok_or("edition has no stable reference")?,
            EntityRef::of(catalog, EntityKind::Release, *id)
                .ok_or("edition has no stable reference")?,
        ),
    };
    let seed = RelationRef {
        source: EntityRef::new(
            EntityKind::Artist,
            if artist_mbid.is_empty() {
                format!("manual:{}", graph::credit_artist_name_key(artist_name))
            } else {
                format!("mbid:{artist_mbid}")
            },
        ),
        kind: format!("credit:{role}"),
        target,
        provenance: MANUAL.into(),
        source_id: instrument
            .and_then(text::SearchText::new)
            .map(text::SearchText::into_key),
    };
    let relation_id = format!("manual:{}", seed.id());
    let credit = CreditLink {
        relation_id: Some(relation_id.clone()),
        role_id: None,
        role,
        direction: None,
        artist_mbid: artist_mbid.to_string(),
        artist_name: artist_name.to_string(),
        credited_as: None,
        attributes: instrument
            .map(|name| crate::model::CreditAttribute {
                id: None,
                name: name.to_string(),
                value: None,
                credited_as: None,
            })
            .into_iter()
            .collect(),
        began: None,
        ended: None,
        over: None,
        order: None,
    };
    let existing = match &scope {
        Scope::Edition(id) => held
            .edition_sources_for(catalog, *id)
            .get(*id, MANUAL)
            .cloned(),
        _ => held.get(&entity, MANUAL).cloned(),
    };
    let prior_edition_id = existing
        .as_ref()
        .filter(|record| matches!(&record.facts, Facts::Release(_)) && record.key != entity.key)
        .map(|record| {
            let legacy = RelationRef {
                target: record.entity(),
                ..seed.clone()
            };
            format!("manual:{}", legacy.id())
        });
    let mut facts = existing
        .as_ref()
        .map(|record| record.facts.clone())
        .unwrap_or_else(|| match scope {
            Scope::Edition(_) => Facts::Release(ReleaseFacts::default()),
            _ => Facts::Track(TrackFacts::default()),
        });
    let credits = match (&scope, &mut facts) {
        (Scope::Recording(id), Facts::Track(facts)) => {
            let recording_mbid = catalog
                .recording(*id)
                .and_then(|recording| recording.mbid.clone());
            // One observation can also carry work credits, whose scope is
            // independent. Only its direct credits capture this performance.
            if facts.credits.is_empty() || facts.recording.is_none() {
                facts.recording = recording_mbid;
            } else if facts.recording.as_deref().is_some_and(|held| {
                !recording_mbid
                    .as_deref()
                    .is_some_and(|current| crate::musicbrainz::same_id(held, current))
            }) {
                return Err(
                    "manual credits belong to a different recording; refusing to retarget them"
                        .into(),
                );
            }
            &mut facts.credits
        }
        (Scope::Work { mbid, title, .. }, Facts::Track(facts)) => {
            let index = match facts
                .works
                .iter()
                .position(|work| crate::musicbrainz::same_id(&work.mbid, mbid))
            {
                Some(index) => index,
                None => {
                    facts.works.push(WorkLink {
                        mbid: mbid.clone(),
                        title: title.clone(),
                        credit_only: true,
                        ..Default::default()
                    });
                    facts.works.len() - 1
                }
            };
            &mut facts.works[index].credits
        }
        (Scope::Edition(id), Facts::Release(facts)) => {
            let edition_mbid = catalog
                .release(*id)
                .and_then(|release| release.mbid.clone());
            // This snapshot also carries earlier credits. A new assertion
            // must not move those retained claims onto a different edition.
            if !facts.credits.is_empty()
                && facts
                    .edition_mbid
                    .as_ref()
                    .is_some_and(|held| edition_mbid.as_ref() != Some(held))
            {
                return Err(
                    "manual credits belong to a different edition; refusing to retarget them"
                        .into(),
                );
            }
            facts.edition_mbid = edition_mbid;
            &mut facts.credits
        }
        _ => {
            return Err(
                "manual source record has a different scope; refusing to overwrite it".into(),
            );
        }
    };
    if credits.iter().any(|held| {
        held.relation_id.as_deref() == Some(&relation_id)
            || prior_edition_id
                .as_ref()
                .is_some_and(|id| held.relation_id.as_ref() == Some(id))
            || same_legacy_symbolic_credit(held, &credit)
    }) || already_attached(catalog, held, &scope, &seed, &credit)
    {
        return Err("this exact manual credit is already present".into());
    }
    let expected = RelationRef {
        source: graph::credit_artist_reference(catalog, &credit),
        source_id: Some(relation_id.clone()),
        ..seed
    };
    credits.push(credit);
    held.set(SourceRecord {
        key: existing
            .as_ref()
            .map_or(entity.key, |record| record.key.clone()),
        source: MANUAL.into(),
        source_id: existing.and_then(|record| record.source_id),
        fetched_at: clock::now_seconds(),
        confidence: Confidence::Identified,
        facts,
    });
    let id = graph::edges(catalog, held)
        .into_iter()
        .find(|edge| graph::same_credit_relation(catalog, &edge.reference, &expected))
        .map(|edge| edge.reference.id())
        .unwrap_or(relation_id);
    Ok(id)
}

/// Exclude or restore an exact sourced assertion, preserving the retained evidence.
pub fn exclude(
    catalog: &Catalog,
    held: &mut sources::Sources,
    selector: &str,
    excluded: bool,
) -> Result<(), String> {
    let edges = graph::edges(catalog, held);
    let selector = selector.trim().to_ascii_lowercase();
    // A provider can drop a credit while its saved exclusion remains active.
    // Only the full stored ID can select an exclusion outside the current graph.
    let edge = match graph::select(&edges, &selector) {
        Err(error)
            if !excluded
                && selector.len() == 16
                && !edges.iter().any(|edge| edge.reference.id() == selector) =>
        {
            let mut matching = held.credit_exclusions.iter().filter(|decision| {
                let relation = &decision.relation;
                relation.kind.starts_with("credit:")
                    && relation.provenance != "tags"
                    && relation.id() == selector
            });
            let decision = matching.next().ok_or(error)?;
            if matching.next().is_some() {
                return Err(format!("credit exclusion ID \"{selector}\" is ambiguous"));
            }
            let reference = decision.relation.clone();
            held.restore_credit(&reference);
            return Ok(());
        }
        result => result?,
    };
    if !edge.reference.kind.starts_with("credit:") || edge.reference.provenance == "tags" {
        return Err("only a sourced credit can be excluded; tags remain the local record".into());
    }
    if excluded {
        held.exclude_credit_in(catalog, edge.reference, clock::now_seconds());
    } else if !held.restore_credit_in(catalog, &edge.reference) {
        return Err("this credit has no exclusion to undo".into());
    }
    Ok(())
}

/// Only the owner's manual assertions may be erased; provider evidence stays reversible.
pub fn removable(reference: &RelationRef) -> bool {
    reference.kind.starts_with("credit:") && reference.provenance == MANUAL
}

/// Erase one exact manual relationship, including its exclusion, without touching other scopes.
pub fn remove(
    catalog: &Catalog,
    held: &mut sources::Sources,
    selector: &str,
) -> Result<(), String> {
    let edge = graph::select(&graph::edges(catalog, held), selector)?;
    if !removable(&edge.reference) {
        return Err("only a manual credit can be permanently removed".into());
    }
    for record in held.records.iter_mut().filter(|r| r.source == MANUAL) {
        let candidate = |credit: &CreditLink| {
            credit.relation_id == edge.reference.source_id
                && Some(credit.role.as_str()) == edge.reference.kind.strip_prefix("credit:")
        };
        let contains_candidate = match &record.facts {
            Facts::Track(facts) => facts
                .credits
                .iter()
                .chain(facts.works.iter().flat_map(|work| &work.credits))
                .any(candidate),
            Facts::Release(facts) => facts.credits.iter().any(candidate),
            _ => false,
        };
        if !contains_candidate {
            continue;
        }
        // Project through the same scope/identity policy as graph reads. A raw relation ID
        // alone is insufficient: imported observations can reuse it in another scope.
        let observation = sources::Sources {
            records: vec![record.clone()],
            ..Default::default()
        };
        let matches = |reference: Option<RelationRef>| {
            reference.is_some_and(|r| graph::same_credit_relation(catalog, &edge.reference, &r))
        };
        let recording = observation
            .credit_links(catalog)
            .into_iter()
            .filter(|link| matches(graph::credit_reference(catalog, link)))
            .collect::<Vec<_>>();
        let editions = observation
            .edition_credit_links(catalog)
            .into_iter()
            .filter(|link| matches(graph::edition_credit_reference(catalog, link)))
            .collect::<Vec<_>>();
        match &mut record.facts {
            Facts::Track(facts) => {
                facts.credits.retain(|credit| {
                    !recording
                        .iter()
                        .any(|link| link.work.is_none() && link.credit == *credit)
                });
                for work in &mut facts.works {
                    work.credits.retain(|credit| {
                        !recording.iter().any(|link| {
                            link.work
                                .as_ref()
                                .is_some_and(|scope| scope.mbid == work.mbid)
                                && link.credit == *credit
                        })
                    });
                }
            }
            Facts::Release(facts) => facts
                .credits
                .retain(|credit| !editions.iter().any(|link| link.credit == *credit)),
            _ => {}
        }
    }
    held.restore_credit_in(catalog, &edge.reference);
    Ok(())
}

/// The observation host can change without changing the user's assertion.
/// Existing projections keep scope/attachment separate from trust/exclusion.
fn already_attached(
    catalog: &Catalog,
    held: &sources::Sources,
    scope: &Scope,
    seed: &RelationRef,
    new: &CreditLink,
) -> bool {
    // Identifying a previously local recording changes its seed. Retain only
    // the deterministic IDs of its still-current file placements as aliases.
    let mut legacy_ids = if let Scope::Recording(recording_id) = scope
        && let Some(recording) = catalog
            .recording(*recording_id)
            .filter(|recording| recording.mbid.is_some())
    {
        let mut local_seed = seed.clone();
        recording
            .track_ids
            .iter()
            .filter_map(|id| {
                let track = catalog.track(*id)?;
                let file = catalog.file(track.file_id)?;
                Some(track.source_key(&file.path))
            })
            .map(|key| {
                local_seed.target.key = format!("local:{key}");
                format!("manual:{}", local_seed.id())
            })
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    // Older recording and work seeds retained the UUID's original spelling.
    let mut previous_seed = seed.clone();
    for record in held.records.iter().filter(|record| record.source == MANUAL) {
        let Facts::Track(facts) = &record.facts else {
            continue;
        };
        match scope {
            Scope::Recording(_) => {
                if let Some(recording) = &facts.recording
                    && recording != &seed.target.key
                    && crate::musicbrainz::same_id(recording, &seed.target.key)
                {
                    previous_seed.target.key.clone_from(recording);
                    legacy_ids.push(format!("manual:{}", previous_seed.id()));
                }
            }
            Scope::Work { mbid, .. } => {
                for work in facts
                    .works
                    .iter()
                    .filter(|work| crate::musicbrainz::same_id(&work.mbid, mbid))
                {
                    previous_seed.target.key.clone_from(&work.mbid);
                    legacy_ids.push(format!("manual:{}", previous_seed.id()));
                }
            }
            Scope::Edition(_) => break,
        }
    }
    legacy_ids.sort_unstable();
    legacy_ids.dedup();
    let same_id = |credit: &CreditLink| {
        credit.relation_id.as_deref().is_some_and(|held| {
            Some(held) == new.relation_id.as_deref()
                || legacy_ids
                    .binary_search_by(|local| local.as_str().cmp(held))
                    .is_ok()
        }) || same_legacy_symbolic_credit(credit, new)
    };
    // Most additions have a new ID. Avoid allocating projections unless a
    // retained manual assertion could already supply this exact credit.
    if !held.records.iter().any(|record| {
        record.source == MANUAL
            && match (scope, &record.facts) {
                (Scope::Recording(_), Facts::Track(facts)) => facts.credits.iter().any(same_id),
                (Scope::Work { mbid, .. }, Facts::Track(facts)) => facts
                    .works
                    .iter()
                    .filter(|work| crate::musicbrainz::same_id(&work.mbid, mbid))
                    .any(|work| work.credits.iter().any(same_id)),
                _ => false,
            }
    }) {
        return false;
    }
    held.credit_links(catalog).iter().any(|link| {
        link.source == MANUAL
            && same_id(&link.credit)
            && match scope {
                Scope::Recording(recording_id) => {
                    link.work.is_none() && link.recording_id == *recording_id
                }
                Scope::Work { mbid, .. } => link
                    .work
                    .as_ref()
                    .is_some_and(|work| crate::musicbrainz::same_id(&work.mbid, mbid)),
                // Editions retain their existing exact local-key guard.
                Scope::Edition(_) => false,
            }
    })
}

// Older IDs used an empty folded key for punctuation-only names or instruments.
fn same_legacy_symbolic_credit(held: &CreditLink, new: &CreditLink) -> bool {
    let artist_name = text::SearchText::new(&new.artist_name);
    let symbolic_artist = new.artist_mbid.is_empty()
        && matches!(artist_name.as_ref(), Some(text::SearchText::Literal(_)));
    let symbolic_instrument = matches!(
        new.attributes.as_slice(),
        [instrument] if matches!(text::SearchText::new(&instrument.name), Some(text::SearchText::Literal(_)))
    );
    if !(symbolic_artist || symbolic_instrument) || held.role != new.role {
        return false;
    }
    let same_instrument = match (held.attributes.as_slice(), new.attributes.as_slice()) {
        ([held], [new]) => {
            held.id == new.id
                && held.value == new.value
                && held.credited_as == new.credited_as
                && text::SearchText::new(&new.name)
                    .is_some_and(|name| name.matches_exactly(&held.name))
        }
        _ => held.attributes == new.attributes,
    };
    same_instrument
        && if new.artist_mbid.is_empty() {
            held.artist_mbid.is_empty()
                && artist_name.is_some_and(|name| name.matches_exactly(&held.artist_name))
        } else {
            crate::musicbrainz::same_id(&held.artist_mbid, &new.artist_mbid)
        }
}

fn representative_track(catalog: &Catalog, recording_id: Id) -> Result<EntityRef, String> {
    catalog
        .recording(recording_id)
        .ok_or_else(|| "recording is not in the local catalog".to_string())?
        .track_ids
        .iter()
        .filter_map(|&id| EntityRef::of(catalog, EntityKind::Track, id))
        .min_by(|left, right| left.key.cmp(&right.key))
        .ok_or_else(|| "recording has no local file".to_string())
}

/// Resolve an exact local edition key or a MusicBrainz edition ID shared by only one local edition.
pub fn resolve_edition(catalog: &Catalog, key: &str) -> Result<Option<Id>, String> {
    let mut matching = catalog.releases.iter().filter(|release| {
        release
            .mbid
            .as_deref()
            .is_some_and(|id| crate::musicbrainz::same_id(id, key))
    });
    let first = matching.next();
    if matching.next().is_some() {
        return Err(format!(
            "{key} identifies several local editions; use release:<local release key>"
        ));
    }
    Ok(first
        .map(|release| release.id)
        .or_else(|| EntityRef::new(EntityKind::Release, key).resolve(catalog)))
}

fn resolve_scope(
    catalog: &Catalog,
    sources: &sources::Sources,
    token: &str,
) -> Result<Scope, String> {
    let (kind, key) = token
        .split_once(':')
        .ok_or_else(|| "scope must begin recording:, work:, or release:".to_string())?;
    match kind {
        "recording" => EntityRef::new(EntityKind::Recording, key)
            .resolve(catalog)
            .map(Scope::Recording)
            .ok_or_else(|| format!("no local recording has identity {key}")),
        "release" => resolve_edition(catalog, key)?
            .map(Scope::Edition)
            .ok_or_else(|| format!("no local edition has identity {key}")),
        "work" => {
            let local = catalog
                .works
                .iter()
                .find(|work| crate::musicbrainz::same_id(&work.mbid, key))
                .and_then(|work| {
                    work.recording_ids
                        .first()
                        .copied()
                        .map(|id| (id, work.title.clone()))
                });
            let sourced = sources
                .find_sourced_works(catalog, key)
                .into_iter()
                .find(|work| crate::musicbrainz::same_id(&work.mbid, key))
                .and_then(|work| {
                    work.links
                        .first()
                        .map(|link| (link.recording_id, work.title))
                });
            local
                .or(sourced)
                .map(|(recording_id, title)| Scope::Work {
                    recording_id,
                    mbid: key.into(),
                    title,
                })
                .ok_or_else(|| format!("no local recording is linked to work {key}"))
        }
        _ => Err("scope must begin recording:, work:, or release:".into()),
    }
}

#[cfg(test)]
#[path = "credit_edit_tests.rs"]
mod tests;
