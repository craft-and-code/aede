//! Online fallback for a label without a Wikipedia biography.
//!
//! MusicBrainz supplies the Discogs identifier as a URL relationship. Discogs
//! is never searched by name. Failed refreshes keep the last stored profile.

#![cfg_attr(not(feature = "fetch"), allow(dead_code))]

use aede_core::json::Json;
use aede_core::model::{Catalog, EntityKind, Id};
use aede_core::sources::{self, Facts, LabelFacts, SourceRecord, Sources};
use aede_core::user::EntityRef;
use aede_core::{clock, discogs, musicbrainz};

use super::Res;

/// A completed partial batch, distinct from a provider throttle or an unusable run.
#[derive(Debug)]
pub(super) struct UnavailableLabels(pub usize);

impl std::fmt::Display for UnavailableLabels {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Discogs completed with {} unavailable label(s); saved profiles are retained",
            self.0
        )
    }
}

impl std::error::Error for UnavailableLabels {}

/// Explicit batch fallback for identified labels in the requested name/folder scope.
/// Fresh profiles for the linked identity are reused unless `--full` asks again;
/// dry-run performs no I/O.
pub(super) fn run(
    catalog: &Catalog,
    transport: &mut dyn super::fetch::Ask,
    backoff: &[std::time::Duration],
    held: &mut Sources,
    path: &std::path::Path,
    asked: &super::fetch::Asked,
) -> Res {
    let targets: Vec<_> = catalog
        .labels
        .iter()
        .filter(|label| {
            let Some(entity) = EntityRef::of(catalog, EntityKind::Label, label.id) else {
                return false;
            };
            let musicbrainz = held.get(&entity, sources::MUSICBRAINZ);
            let identified = label.mbid.is_some()
                || musicbrainz.is_some_and(|record| {
                    held.is_trusted(catalog, record)
                        && (record.source_id.is_some() || discogs_link(record).is_some())
                });
            if !super::fetch::reaches(asked.names, &[&label.name])
                || !asked.scope.has_label(&label.key)
                || !identified
                || has_wikipedia_biography(catalog, held, &entity)
            {
                return false;
            }
            if asked.again {
                return true;
            }
            if musicbrainz
                .and_then(discogs_link)
                .is_some_and(|id| rejected_profile(held, &entity, id))
            {
                return false;
            }
            !held.get(&entity, discogs::SOURCE).is_some_and(|record| {
                discogs::fresh(record.fetched_at, clock::now_seconds())
                    && !held.contradicts_linked_identity(catalog, record)
                    && held.is_trusted(catalog, record)
                    && matches!(&record.facts, Facts::Label(facts)
                        if facts.summary.as_ref().is_some_and(|prose| !prose.text.trim().is_empty()))
            })
        })
        .collect();
    println!("{}", crate::ui::section("Discogs label biographies"));
    println!("  {} to refresh", crate::ui::plural(targets.len(), "label"));
    if super::fetch::asked_nothing(
        asked,
        &targets.iter().map(|r| r.name.clone()).collect::<Vec<_>>(),
    ) {
        return Ok(());
    }
    let transport = std::cell::RefCell::new(transport);
    let mut unavailable = 0usize;
    let rate_limited = std::cell::Cell::new(false);
    for (index, label) in targets.iter().enumerate() {
        println!(
            "  {}/{}: {}",
            index + 1,
            targets.len(),
            crate::ui::literal(&label.name)
        );
        let result = refresh(
            catalog,
            label.id,
            held,
            path,
            asked.again,
            &mut |url| {
                super::fetch::ask_with_backoff(*transport.borrow_mut(), url, backoff).map_err(|e| {
                    if matches!(
                        &e,
                        super::fetch::Refusal::RateLimited | super::fetch::Refusal::TooManyRequests
                    ) {
                        rate_limited.set(true);
                    }
                    e.to_string()
                })
            },
            &mut |url| {
                super::fetch::ask_with_backoff(*transport.borrow_mut(), url, backoff).map_err(|e| {
                    if matches!(
                        &e,
                        super::fetch::Refusal::RateLimited | super::fetch::Refusal::TooManyRequests
                    ) {
                        rate_limited.set(true);
                    }
                    e.to_string()
                })
            },
        );
        if let Err(why) = result {
            // A failed source publication is not an unavailable provider profile.
            if why.is::<aede_core::store::StoreError>() {
                return Err(why);
            }
            // A provider throttle exhausts the pass budget; do not turn it into one request per label.
            if rate_limited.get() {
                return Err(format!(
                    "Discogs stopped by provider rate limit: {why}; saved profiles are retained"
                )
                .into());
            }
            unavailable += 1;
            eprintln!(
                "  Discogs label {}: {why}; continuing with the remaining labels.",
                crate::ui::literal(&label.name)
            );
        }
    }
    if unavailable > 0 {
        return Err(UnavailableLabels(unavailable).into());
    }
    Ok(())
}

#[cfg(feature = "fetch")]
pub fn refresh_online(
    catalog: &Catalog,
    label: Id,
    held: &mut Sources,
    path: &std::path::Path,
    retry_rejected_profile: bool,
) -> Res {
    use aede_core::http::Client;

    let agent = Client::identify(
        "Aede",
        env!("CARGO_PKG_VERSION"),
        env!("CARGO_PKG_REPOSITORY"),
    );
    let mut mb = Client::new(agent.clone(), musicbrainz::REQUEST_INTERVAL);
    let mut dc = Client::new(agent, discogs::REQUEST_INTERVAL);
    refresh(
        catalog,
        label,
        held,
        path,
        retry_rejected_profile,
        &mut |url| {
            crate::ui::with_loading("Checking MusicBrainz...", || {
                mb.get_json(url).map_err(|error| error.to_string())
            })
        },
        &mut |url| {
            crate::ui::with_loading("Loading Discogs data...", || {
                dc.get_json(url).map_err(|error| error.to_string())
            })
        },
    )
}

#[cfg(not(feature = "fetch"))]
pub fn refresh_online(
    _catalog: &Catalog,
    _label: Id,
    _held: &mut Sources,
    _path: &std::path::Path,
    _retry_rejected_profile: bool,
) -> Res {
    Err("this build has no network support; --online requires the fetch feature".into())
}

#[cfg_attr(not(feature = "fetch"), allow(dead_code))]
fn refresh(
    catalog: &Catalog,
    label_id: Id,
    held: &mut Sources,
    path: &std::path::Path,
    retry_rejected_profile: bool,
    ask_musicbrainz: &mut dyn FnMut(&str) -> Result<Json, String>,
    ask_discogs: &mut dyn FnMut(&str) -> Result<Json, String>,
) -> Res {
    let label = catalog
        .label(label_id)
        .ok_or("label is no longer in the catalog")?;
    let entity = EntityRef::of(catalog, EntityKind::Label, label_id)
        .ok_or("label has no stable source key")?;

    if has_wikipedia_biography(catalog, held, &entity) {
        println!("  Wikipedia already has a biography for this label; Discogs was not asked.");
        return Ok(());
    }
    let previous = held.get(&entity, sources::MUSICBRAINZ).cloned();
    if previous
        .as_ref()
        .is_some_and(|record| !held.is_trusted(catalog, record))
    {
        return Err(
            "review this label's MusicBrainz identity before fetching its Discogs profile".into(),
        );
    }
    let mut discogs_id = previous.as_ref().and_then(discogs_link);
    if discogs_id.is_none() {
        let mbid = previous
            .as_ref()
            .and_then(|row| super::fetch::lookup_selector(catalog, row).map(str::to_string))
            .or_else(|| label.mbid.clone())
            .filter(|id| musicbrainz::valid_id(id))
            .ok_or("this label has no usable MusicBrainz ID; run aede fetch --labels first")?;
        let url = format!(
            "{}/label/{mbid}?fmt=json&inc={}",
            musicbrainz::WEB_SERVICE,
            musicbrainz::LABEL_INCLUDES
        );
        let answer = ask_musicbrainz(&url).map_err(|why| format!("MusicBrainz: {why}"))?;
        let candidate = musicbrainz::label(&answer)
            .filter(|candidate| {
                // A valid merged ID still identifies the reviewed label.
                musicbrainz::valid_id(&candidate.mbid)
                    && discogs::same_label_name(&label.name, &candidate.name)
            })
            .ok_or("MusicBrainz did not confirm this label's identity")?;
        if let Some(url) = candidate.facts.discogs {
            discogs_id = Some(
                discogs::label_id(&url).ok_or("MusicBrainz gave an unusable Discogs label link")?,
            );
            let review =
                super::fetch::continued_lookup_review(held, &entity, &candidate.mbid, Some(&mbid));
            let mut record = previous.unwrap_or(SourceRecord {
                key: entity.key.clone(),
                source: sources::MUSICBRAINZ.to_string(),
                source_id: Some(mbid.clone()),
                fetched_at: clock::now_seconds(),
                confidence: sources::Confidence::Identified,
                facts: Facts::Label(LabelFacts::default()),
            });
            if let Facts::Label(facts) = &mut record.facts {
                facts.discogs = Some(url);
                facts.lookup_mbid = (musicbrainz::valid_id(&mbid)
                    && !musicbrainz::same_id(&mbid, &candidate.mbid))
                .then_some(mbid)
                .or(facts.lookup_mbid.take());
            }
            record.source_id = Some(candidate.mbid);
            held.set(record);
            if let Some(review) = review {
                held.set_review(review);
            }
            sources::save(held, path)?;
        }
    }
    // Completing a link may reveal a canonical identity with its own rejection.
    // Keep that confirmed evidence, but do not use its relationship as authority.
    if held
        .get(&entity, sources::MUSICBRAINZ)
        .is_some_and(|record| !held.is_trusted(catalog, record))
    {
        return Err(
            "review this label's MusicBrainz identity before fetching its Discogs profile".into(),
        );
    }
    let id = discogs_id.ok_or("MusicBrainz has no Discogs link for this label")?;
    if !retry_rejected_profile && rejected_profile(held, &entity, id) {
        println!("  The linked Discogs profile has an existing rejection.");
        return Ok(());
    }
    let source_id = id.to_string();
    let answer = ask_discogs(&discogs::api_url(id)).map_err(|why| format!("Discogs: {why}"))?;
    let mut prose = discogs::profile(&answer, id, &label.name)
        .ok_or("Discogs returned no profile matching this label")?;
    let markup = prose.text.clone();
    let label_ids = discogs::referenced_labels(&markup);
    let artist_ids = discogs::referenced_artists(&markup);
    let now = clock::now_seconds();
    let cached_text = held
        .get(&entity, discogs::SOURCE)
        .filter(|record| {
            (!label_ids.is_empty() || !artist_ids.is_empty())
                && record.source_id.as_deref() == Some(source_id.as_str())
                && discogs::fresh(record.fetched_at, now)
                && held.is_trusted(catalog, record)
        })
        .and_then(|record| {
            let Facts::Label(facts) = &record.facts else {
                return None;
            };
            let summary = facts.summary.as_ref()?;
            (!summary.text.trim().is_empty()
                && facts.summary_markup.as_deref() == Some(markup.as_str())
                && discogs::referenced_labels(&summary.text).is_empty()
                && discogs::referenced_artists(&summary.text).is_empty())
            .then(|| (summary.text.clone(), record.fetched_at))
        });
    let (text, fetched_at) = if let Some(cached) = cached_text {
        // The bundle remains as old as its unchecked linked names. Repeated
        // profile visits must not renew those names indefinitely.
        cached
    } else {
        let names_to_resolve =
            label_ids.len() + artist_ids.len() - usize::from(label_ids.contains(&id));
        if names_to_resolve > 0 {
            println!("  Resolving {names_to_resolve} Discogs names...");
        }
        let mut labels = std::collections::BTreeMap::new();
        for linked_id in label_ids {
            let name = if linked_id == id {
                discogs::label_name(&answer, id)
            } else {
                let linked = ask_discogs(&discogs::api_url(linked_id))
                    .map_err(|why| format!("Discogs linked label {linked_id}: {why}"))?;
                discogs::label_name(&linked, linked_id)
            }
            .ok_or_else(|| format!("Discogs did not identify linked label {linked_id}"))?;
            labels.insert(linked_id, name);
        }
        let mut artists = std::collections::BTreeMap::new();
        for artist_id in artist_ids {
            let answer = ask_discogs(&discogs::artist_api_url(artist_id))
                .map_err(|why| format!("Discogs linked artist {artist_id}: {why}"))?;
            let name = discogs::artist_name(&answer, artist_id)
                .ok_or_else(|| format!("Discogs did not identify linked artist {artist_id}"))?;
            artists.insert(artist_id, name);
        }
        (discogs::render_profile(&markup, &labels, &artists), now)
    };
    if text.trim().is_empty() {
        return Err("Discogs returned a profile with no readable text".into());
    }
    prose.text = text;
    held.set(SourceRecord {
        key: entity.key,
        source: discogs::SOURCE.to_string(),
        source_id: Some(source_id),
        fetched_at,
        // This source was reached by its exact linked numeric identifier.
        // The reviewed MusicBrainz match keeps its own original confidence.
        confidence: sources::Confidence::Identified,
        facts: Facts::Label(LabelFacts {
            summary: Some(prose),
            summary_markup: Some(markup),
            ..Default::default()
        }),
    });
    sources::save(held, path)?;
    Ok(())
}

fn discogs_link(record: &SourceRecord) -> Option<u64> {
    let Facts::Label(facts) = &record.facts else {
        return None;
    };
    facts.discogs.as_deref().and_then(discogs::label_id)
}

fn rejected_profile(held: &Sources, entity: &EntityRef, id: u64) -> bool {
    held.review_for_identity(entity, discogs::SOURCE, Some(&id.to_string()))
        .is_some_and(|review| review.decision == sources::ReviewDecision::Rejected)
}

/// Only a usable biography can satisfy the Wikipedia-first fallback policy.
fn has_wikipedia_biography(catalog: &Catalog, held: &Sources, entity: &EntityRef) -> bool {
    held.get(entity, "wikipedia")
        .filter(|record| held.is_trusted(catalog, record))
        .is_some_and(
            |record| matches!(&record.facts, Facts::Label(facts) if facts.summary.is_some()),
        )
}

#[cfg(test)]
#[path = "discogs_tests.rs"]
mod tests;
