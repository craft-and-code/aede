//! `fetch --summaries`: the second pass, which asks Wikipedia for prose.
//!
//! It is a second pass rather than part of the first because it depends on the
//! first. MusicBrainz is what supplies the `wikidata` link, and that link is
//! the only reliable way from an artist or label to an article about them:
//! searching Wikipedia by name would put "Manson" in front of a reader and
//! call it a description.
//!
//! **Two requests per entity, on top of one.** The Wikidata entity holds a
//! page *title* per language; the title then has to be turned into a summary.
//! For six hundred artists that is twenty minutes added to ten, which is why
//! it is asked for rather than assumed — and why this pass, like the first,
//! saves after every answer.
//!
//! What is decided here is only the walk. Which article, in which language,
//! and what may be stored from it are [`aede_core::wikipedia`]'s, and are
//! proven there without a network.

// Same reason as `fetch`: the walk is tested in every build, only the reaching
// of a network needs the feature.
#![cfg_attr(not(feature = "fetch"), allow(dead_code))]

use aede_core::sources::{self, Facts, SourceRecord};
use aede_core::user::EntityRef;
use aede_core::{clock, wikipedia};

use crate::ui;

use super::Res;
use super::fetch::{Ask, ask_with_backoff, defer, queue};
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

    // Two requests each, at the same polite rate, so the estimate is as
    // honest as the one `fetch` prints — and it has to be, because this is
    // the pass a reader did not have to run.
    let total_ms = targets.len() as u64 * 2 * wikipedia::REQUEST_INTERVAL.as_millis() as u64;
    println!(
        "  {} with a wikidata link, two requests each, about {}",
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
    while let Some((target, retried)) = pending.pop_front() {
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
        let Some(article) = wikipedia::article(&entity_doc, &target.id, &langs) else {
            // An entity with no article in any language asked for is a real
            // answer, and recording it is what stops the next run asking again.
            empty += 1;
            store(held, target, None, requested_languages);
            sources::save(held, path)?;
            done += 1;
            continue;
        };

        let summary_doc =
            match ask_with_backoff(transport, &wikipedia::summary_url(&article), backoff) {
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
        if let Err(why) = wikipedia::validate_summary(&summary_doc) {
            failed += 1;
            done += 1;
            super::fetch::report_failed(&target.name, &why);
            continue;
        }
        if summary_doc
            .get("lang")
            .is_some_and(|language| language.as_str() != Some(article.lang.as_str()))
        {
            failed += 1;
            done += 1;
            super::fetch::report_failed(
                &target.name,
                &"Wikipedia returned a different article language; existing biography retained",
            );
            continue;
        }
        match wikipedia::prose(&summary_doc, &article) {
            Some(prose) => {
                stored += 1;
                store(held, target, Some(prose), requested_languages);
            }
            None => {
                empty += 1;
                store(held, target, None, requested_languages);
            }
        }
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
    for record in &held.records {
        if record.source != sources::MUSICBRAINZ || !held.is_trusted(catalog, record) {
            continue;
        }
        // The key is the artist's normalised name, and it is the only name
        // this pass has: it never reads the catalog.
        if !super::fetch::reaches(wanted, &[record.key.as_str()]) {
            continue;
        }
        // Which is also why a folder arrives here already turned into a set of
        // those same keys: the walk that answers "who is on that shelf" needs
        // the catalog, and it was done once, in `fetch`, before any pass ran.
        let wikidata = match &record.facts {
            Facts::Artist(artist) if scope.has_artist(&record.key) => artist.wikidata.as_deref(),
            Facts::Label(label) if scope.has_label(&record.key) => label.wikidata.as_deref(),
            _ => None,
        };
        let Some(id) = wikidata.and_then(wikipedia::entity_id) else {
            continue;
        };
        let entity = record.entity();
        if !again
            && held
                .review_for_identity(&entity, wikipedia::SOURCE, Some(&id))
                .is_some_and(|review| review.decision == sources::ReviewDecision::Rejected)
        {
            continue;
        }
        if !again
            && held.get(&entity, wikipedia::SOURCE).is_some_and(|cached| {
                if cached.source_id.as_deref() != Some(id.as_str()) {
                    return false;
                }
                let (summary, completed) = match &cached.facts {
                    Facts::Artist(facts) => (&facts.summary, &facts.summary_languages),
                    Facts::Label(facts) => (&facts.summary, &facts.summary_languages),
                    _ => return false,
                };
                // A preferred-language legacy extract is already sufficient. An English
                // fallback or empty answer is complete only for its recorded preference.
                completed == langs
                    || summary
                        .as_ref()
                        .is_some_and(|prose| Some(&prose.lang) == langs.first())
            })
        {
            continue;
        }
        targets.push(Target {
            // The key is the artist's normalised name, which is also the only
            // name this pass has: it never reads the catalog.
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
/// of making sure they get the English one. `fr_FR.UTF-8` and `fr` both mean
/// French; anything unrecognisable is ignored rather than sent out as a
/// hostname that does not exist.
///
/// English is always last, because for a great many artists it is the only
/// article there is — and it is only *last*, so it never displaces a reader's
/// own language when both exist.
pub fn preferred_langs(locale: Option<&str>) -> Vec<String> {
    let mut langs: Vec<String> = Vec::new();
    if let Some(code) = locale
        .map(|l| l.split(['_', '.', '@']).next().unwrap_or("").to_lowercase())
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
