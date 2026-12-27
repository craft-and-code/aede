//! `fetch --summaries`: the second pass, which asks Wikipedia for prose.
//!
//! It is a second pass rather than part of the first because it depends on the
//! first. MusicBrainz is what supplies the `wikidata` link, and that link is
//! the only reliable way from an artist or label to an article about them:
//! searching Wikipedia by name would put "Manson" in front of a reader and
//! call it a description.
//!
//! The Wikidata entity holds a page *title* per language. The pass reads the
//! corresponding summaries in preference order until it finds usable prose.
//! Like the first pass, it saves after each completed entity.
//!
//! What is decided here is only the walk. Which article, in which language,
//! and what may be stored from it are [`aede_core::wikipedia`]'s, and are
//! proven there without a network.

// Same reason as `fetch`: the walk is tested in every build, only the reaching
// of a network needs the feature.
#![cfg_attr(not(feature = "fetch"), allow(dead_code))]

use std::collections::BTreeMap;

use aede_core::model::{Catalog, EntityKind, Id};
use aede_core::sources::{self, Facts, SourceRecord};
use aede_core::user::EntityRef;
use aede_core::{clock, wikipedia};

use crate::ui;

use super::Res;
use super::fetch::{Ask, Refusal, ask_with_backoff, defer, queue};
#[path = "summary_artist_links.rs"]
mod artist_links;

/// An artist or label to ask about: where to file the answer, what to call it, and
/// the Wikidata id MusicBrainz gave.
struct Target {
    entity: EntityRef,
    name: String,
    id: String,
}

/// The pass, with everything it cannot decide handed in.
///
/// `held` is taken by value and given back so that the caller keeps one copy
/// of the layer: two passes writing two copies of `sources.json` is how the
/// second silently discards the first.
pub fn run(
    transport: &mut dyn Ask,
    backoff: &[std::time::Duration],
    langs: &[String],
    held: &mut sources::Sources,
    path: &std::path::Path,
    asked: &super::fetch::Asked,
    catalog: Option<&aede_core::model::Catalog>,
) -> Res {
    // Name-search results are abbreviated. Only an already trusted identity may
    // supply the exact lookup that completes its missing Wikipedia bridge.
    artist_links::complete(transport, backoff, held, path, asked, catalog)?;
    let (wanted, again) = (asked.names, asked.again);
    let targets = targets(held, wanted, asked.scope, again, catalog, langs);
    println!("{}", ui::section("Summaries"));
    if targets.is_empty() {
        // A name that reached nothing is its own answer, and not the general
        // one: telling somebody who typed a name to "run fetch first" sends
        // them to re-run a pass that would have nothing to do either. A folder
        // that reached nothing is the same answer, asked the other way round.
        if !wanted.is_empty() || !asked.scope.is_empty() {
            println!(
                "  {}",
                ui::dim(&ui::literal(&super::fetch::nothing_named(
                    wanted,
                    asked.scope,
                    self::targets(held, wanted, asked.scope, true, catalog, langs).len()
                )))
            );
            return Ok(());
        }
        println!(
            "  {}",
            ui::dim(
                "nothing to ask about: run fetch first, and note that MusicBrainz \
                 has no wikidata link for every artist"
            )
        );
        return Ok(());
    }

    let requests_per_entity = 1 + langs.len();
    let total_ms = targets.len() as u64
        * requests_per_entity as u64
        * wikipedia::REQUEST_INTERVAL.as_millis() as u64;
    println!(
        "  {} with a wikidata link, up to {requests_per_entity} requests each before retries, about {}",
        ui::plural(targets.len(), "entity"),
        ui::long_duration(total_ms)
    );
    println!(
        "  {}",
        ui::dim(&format!(
            "articles are looked for in {}, in that order",
            langs.join(", ")
        ))
    );

    if super::fetch::asked_nothing(
        asked,
        &targets.iter().map(|t| t.name.clone()).collect::<Vec<_>>(),
    ) {
        return Ok(());
    }

    let requested_languages = langs;
    let langs: Vec<&str> = langs.iter().map(String::as_str).collect();
    let (mut stored, mut empty, mut failed) = (0usize, 0usize, 0usize);
    let mut pending = queue(&targets);
    let mut done = 0usize;
    let total = targets.len();
    'targets: while let Some((target, retried)) = pending.pop_front() {
        print!("\r  asking: {}/{}", done + 1, total);
        let _ = std::io::Write::flush(&mut std::io::stdout());

        let entity_doc =
            match ask_with_backoff(transport, &wikipedia::entity_data_url(&target.id), backoff) {
                Ok(doc) => doc,
                Err(why) if why.must_stop() => return Err(why.into()),
                Err(why) if defer(&mut pending, target, retried, &why) => {
                    continue;
                }
                Err(why) => {
                    failed += 1;
                    done += 1;
                    super::fetch::report_failed(&target.name, &why);
                    continue;
                }
            };
        if let Err(why) = wikipedia::validate_entity(&entity_doc, &target.id) {
            failed += 1;
            done += 1;
            super::fetch::report_failed(&target.name, &why);
            continue;
        }
        let mut prose = None;
        for article in wikipedia::articles(&entity_doc, &target.id, &langs) {
            match article_prose(transport, backoff, &article) {
                Ok(Some(summary)) => {
                    prose = Some(summary);
                    break;
                }
                Ok(None) => {}
                Err(why) if why.must_stop() => return Err(why.into()),
                Err(why) if defer(&mut pending, target, retried, &why) => {
                    continue 'targets;
                }
                Err(why) => {
                    failed += 1;
                    done += 1;
                    super::fetch::report_failed(&target.name, &why);
                    continue 'targets;
                }
            }
        }
        if prose.is_some() {
            stored += 1;
        } else {
            empty += 1;
        }
        store(held, target, prose, requested_languages);
        sources::save(held, path)?;
        done += 1;
    }
    println!();

    println!(
        "{} {stored} stored, {empty} with nothing to say, {failed} failed",
        ui::green("→")
    );
    println!(
        "  {}",
        ui::dim(&format!(
            "wikipedia text is {LICENCE}: it is stored with the page it came from, \
             and shown with it",
            LICENCE = wikipedia::LICENCE
        ))
    );
    Ok(())
}

fn article_prose(
    transport: &mut dyn Ask,
    backoff: &[std::time::Duration],
    article: &wikipedia::Article,
) -> Result<Option<sources::Prose>, Refusal> {
    let doc = match ask_with_backoff(transport, &wikipedia::summary_url(article), backoff) {
        Err(Refusal::Missing) => return Ok(None),
        result => result?,
    };
    wikipedia::validate_summary(&doc).map_err(|why| Refusal::Failed(why.into()))?;
    if doc
        .get("lang")
        .is_some_and(|language| language.as_str() != Some(article.lang.as_str()))
    {
        return Err(Refusal::Failed(
            "Wikipedia returned a different article language; existing biography retained".into(),
        ));
    }
    Ok(wikipedia::prose(&doc, article))
}

/// Files what Wikipedia said, including when that was nothing.
///
/// A record with an empty summary is not a wasted row: "asked, and there is no
/// article" is exactly what the layer exists to keep apart from "never asked",
/// and without it every run would ask about the same artists forever.
fn store(
    held: &mut sources::Sources,
    target: &Target,
    prose: Option<aede_core::sources::Prose>,
    langs: &[String],
) {
    let facts = match target.entity.kind {
        aede_core::model::EntityKind::Artist => Facts::Artist(aede_core::sources::ArtistFacts {
            summary: prose,
            summary_languages: langs.to_vec(),
            ..Default::default()
        }),
        aede_core::model::EntityKind::Label => Facts::Label(aede_core::sources::LabelFacts {
            summary: prose,
            summary_languages: langs.to_vec(),
            ..Default::default()
        }),
        _ => return,
    };
    held.set(SourceRecord {
        key: target.entity.key.clone(),
        source: wikipedia::SOURCE.to_string(),
        // The Wikidata id, which is what makes a second run an update: the
        // article title can change, the entity does not.
        source_id: Some(target.id.clone()),
        fetched_at: clock::now_seconds(),
        // Reached by identifier, through a link MusicBrainz asserts. Nothing
        // was matched by name anywhere in this pass, which is the whole reason
        // it goes through Wikidata.
        confidence: aede_core::sources::Confidence::Identified,
        facts,
    });
}

/// How many artists this pass would ask about, if it ran now.
///
/// Deliberately the same function as the walk, counted rather than re-derived.
/// `fetch` prints this to offer the second pass at the moment it becomes
/// possible, and an offer that counted differently from the run it offers is
/// worse than no offer at all.
pub fn waiting(
    held: &sources::Sources,
    catalog: Option<&aede_core::model::Catalog>,
    langs: &[String],
) -> usize {
    targets(held, &[], &super::fetch::EVERYTHING, false, catalog, langs).len()
}

fn artist_in_scope(
    catalog: &Catalog,
    held: &sources::Sources,
    selected: &BTreeMap<Id, &SourceRecord>,
    record: &SourceRecord,
    wanted: &[String],
    scope: &super::fetch::Scope,
) -> bool {
    let entity = record.entity();
    let artist = entity.resolve(catalog).and_then(|id| catalog.artist(id));
    if let Some(artist) = artist {
        // Use the canonical key for the folder restriction but keep the
        // original reference for its provider data and review.
        selected
            .get(&artist.id)
            .is_some_and(|claim| std::ptr::eq(*claim, record))
            && aede_core::places::artist_claim_is_trusted(catalog, held, artist, record)
            && scope.has_artist(&artist.key)
            && super::fetch::reaches(wanted, &[&artist.name, &artist.key, &entity.key])
    } else {
        held.is_trusted(catalog, record)
            && scope.has_artist(&entity.key)
            && super::fetch::reaches(wanted, &[&entity.key])
    }
}

/// Who to ask about: artists and labels MusicBrainz gave a Wikidata link for.
///
/// Reads the layer rather than the catalog, because the link is the input and
/// the catalog does not hold it. An artist whose record has already been
/// fetched is skipped unless `again`, for the reason `fetch` skips them: a
/// second run should cost what changed.
fn targets(
    held: &sources::Sources,
    wanted: &[String],
    scope: &super::fetch::Scope,
    again: bool,
    catalog: Option<&aede_core::model::Catalog>,
    langs: &[String],
) -> Vec<Target> {
    let mut targets = Vec::new();
    let empty = aede_core::model::Catalog::default();
    let catalog = catalog.unwrap_or(&empty);
    let selected = aede_core::places::musicbrainz_artist_claims(catalog, held);
    for record in &held.records {
        if record.source != sources::MUSICBRAINZ {
            continue;
        }
        let entity = record.entity();
        let wikidata = match &record.facts {
            Facts::Artist(artist)
                if artist_in_scope(catalog, held, &selected, record, wanted, scope) =>
            {
                artist.wikidata.as_deref()
            }
            Facts::Label(label)
                if held.is_trusted(catalog, record)
                    && scope.has_label(&record.key)
                    && super::fetch::reaches(wanted, &[&record.key]) =>
            {
                label.wikidata.as_deref()
            }
            _ => None,
        };
        let Some(id) = wikidata.and_then(wikipedia::entity_id) else {
            continue;
        };
        let rejected = |reference: &EntityRef| {
            held.review_for_identity(reference, wikipedia::SOURCE, Some(&id))
                .is_some_and(|review| review.decision == sources::ReviewDecision::Rejected)
        };
        let current = (entity.kind == EntityKind::Artist)
            .then(|| entity.resolve(catalog))
            .flatten()
            .and_then(|id| EntityRef::of(catalog, EntityKind::Artist, id))
            .filter(|local| local != &entity);
        if !again && (rejected(&entity) || current.as_ref().is_some_and(rejected)) {
            continue;
        }
        // The current biography is what detail views open. A legacy MusicBrainz
        // bridge should update that row if it already exists.
        let entity = current
            .filter(|local| held.get(local, wikipedia::SOURCE).is_some())
            .unwrap_or(entity);
        if !again
            && held.get(&entity, wikipedia::SOURCE).is_some_and(|cached| {
                if cached.source_id.as_deref() != Some(id.as_str())
                    || !held.is_trusted(catalog, cached)
                {
                    return false;
                }
                let (summary, completed) = match &cached.facts {
                    Facts::Artist(facts) => (&facts.summary, &facts.summary_languages),
                    Facts::Label(facts) => (&facts.summary, &facts.summary_languages),
                    _ => return false,
                };
                // A preferred-language legacy extract is already sufficient. An English
                // fallback or empty answer is complete only for its recorded preference.
                match summary {
                    Some(prose) => {
                        prose.is_usable()
                            && (completed == langs || Some(&prose.lang) == langs.first())
                    }
                    None => completed == langs,
                }
            })
        {
            continue;
        }
        targets.push(Target {
            name: entity.key.clone(),
            entity,
            id,
        });
    }
    targets
}

/// The languages to look for an article in, best first.
///
/// Taken from the environment rather than from an option: a French reader
/// wants the French article, and asking them to say so on every run is a way
/// of making sure they get the English one. `fr_FR.UTF-8`, `fr-CA` and `fr`
/// all select French. Unknown locale shapes fall back to English.
///
/// English is always last, because for a great many artists it is the only
/// article there is — and it is only *last*, so it never displaces a reader's
/// own language when both exist.
pub fn preferred_langs(locale: Option<&str>) -> Vec<String> {
    let mut langs: Vec<String> = Vec::new();
    if let Some(code) = locale
        .map(|l| {
            l.split(['_', '-', '.', '@'])
                .next()
                .unwrap_or("")
                .to_lowercase()
        })
        .filter(|c| c.len() == 2 && c.bytes().all(|b| b.is_ascii_lowercase()))
    {
        langs.push(code);
    }
    for fallback in wikipedia::FALLBACK_LANGS {
        if !langs.iter().any(|l| l == fallback) {
            langs.push(fallback.to_string());
        }
    }
    langs
}

#[cfg(test)]
#[path = "summaries_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "summary_language_tests.rs"]
mod language_tests;
