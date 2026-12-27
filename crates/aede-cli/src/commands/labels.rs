//! `fetch --labels`: a record label's own MusicBrainz identifier.
//!
//! # The gap this closes
//!
//! Fetching an album's release already reads a label's identifier off the
//! answer, when the very `label-info` entry that names it also carries one —
//! see [`aede_core::sources::ReleaseFacts::label_mbid`]. That is passive: it
//! only ever reaches a label through a release this catalog happened to look
//! up, and by the first entry that named one on a release crediting several.
//! A label credited only on releases this build never reached — a compilation
//! nobody has fetched, an edition MusicBrainz itself lists with no address for
//! its own label — is passed over, silently, for ever.
//!
//! This pass asks about the label directly, closing that gap the same way
//! `fetch` itself closes it for artists and albums: by asking MusicBrainz.
//!
//! # A lookup where one is free, a search otherwise
//!
//! `MUSICBRAINZ_LABELID` can name the label directly. Without that tag, the
//! pass can refresh a trusted label identity or use the passive capture from a
//! release. [`known_mbids`] checks that the trusted credits agree before asking
//! an exact **lookup**. Without one unambiguous identifier it uses a **search**
//! by name, scored and refused below the floor like every other guess in this layer.
//!
//! # What is stored
//!
//! The identifier, in [`aede_core::sources::SourceRecord::source_id`], and
//! the Wikidata link when the label has one.

// Compiled in every build, for the reason `fetch` is.
#![cfg_attr(not(feature = "fetch"), allow(dead_code))]

use aede_core::json::Json;
use aede_core::model::{Catalog, EntityKind};
use aede_core::sources::{self, Confidence, EditionSources, Facts, LabelFacts, SourceRecord};
use aede_core::user::EntityRef;
use aede_core::{clock, musicbrainz, text};
use std::collections::BTreeMap;

use crate::ui;

use super::Res;
use super::fetch::{Ask, ask_with_backoff, defer, queue};

/// A label to ask about, and how to ask.
struct Target {
    entity: EntityRef,
    name: String,
    /// An exact selector from a tag, a trusted label claim or a release credit.
    known_mbid: Option<String>,
    /// A refresh of a reviewed match keeps the original confidence.
    lookup_confidence: Confidence,
}

impl Target {
    /// Where to ask, which is decided entirely by whether an identifier is
    /// already known.
    fn url(&self) -> String {
        match &self.known_mbid {
            Some(mbid) => format!(
                "{}/label/{mbid}?fmt=json&inc={}",
                musicbrainz::WEB_SERVICE,
                musicbrainz::LABEL_INCLUDES
            ),
            None => format!(
                "{}/label/?query={}&fmt=json&limit=5",
                musicbrainz::WEB_SERVICE,
                super::fetch::encode(&musicbrainz::escape_query(&self.name))
            ),
        }
    }

    /// What the answer means, which depends on how it was asked for.
    fn read(
        &self,
        answer: &Json,
    ) -> Result<(musicbrainz::Candidate<LabelFacts>, Confidence), musicbrainz::NoMatch> {
        match &self.known_mbid {
            Some(_) => musicbrainz::label(answer)
                .filter(|candidate| musicbrainz::valid_id(&candidate.mbid))
                .map(|c| (c, self.lookup_confidence))
                .ok_or(musicbrainz::NoMatch::Nothing),
            None => {
                let mut candidates = musicbrainz::labels(answer);
                candidates.retain(|candidate| musicbrainz::valid_id(&candidate.mbid));
                musicbrainz::best_match(&candidates, &self.name)
            }
        }
    }
}

/// The pass.
pub fn run(
    catalog: &Catalog,
    transport: &mut dyn Ask,
    backoff: &[std::time::Duration],
    held: &mut sources::Sources,
    path: &std::path::Path,
    asked: &super::fetch::Asked,
) -> Res {
    let targets = targets(catalog, held, asked.names, asked.scope, asked.again);
    println!("{}", ui::section("Labels"));
    if targets.is_empty() {
        super::fetch::print_nothing_to_ask(asked);
        return Ok(());
    }

    let requests = targets.len()
        + targets
            .iter()
            .filter(|target| target.known_mbid.is_none())
            .count();
    let total_ms = requests as u64 * musicbrainz::REQUEST_INTERVAL.as_millis() as u64;
    println!(
        "  {}, up to {requests} requests, about {}",
        ui::plural(targets.len(), "label"),
        ui::long_duration(total_ms)
    );
    let known = targets.iter().filter(|t| t.known_mbid.is_some()).count();
    if known > 0 {
        println!(
            "  {}",
            ui::dim(&format!(
                "{} with an identifier already available for direct lookup",
                ui::plural(known, "label")
            ))
        );
    }

    if super::fetch::asked_nothing(
        asked,
        &targets.iter().map(|t| t.name.clone()).collect::<Vec<_>>(),
    ) {
        return Ok(());
    }

    let (mut stored, mut refused, mut failed) = (0usize, 0usize, 0usize);
    let mut pending = queue(&targets);
    let mut done = 0usize;
    let total = targets.len();
    while let Some((target, retried)) = pending.pop_front() {
        print!("\r  asking: {}/{}", done + 1, total);
        let _ = std::io::Write::flush(&mut std::io::stdout());

        let answer = match ask_with_backoff(transport, &target.url(), backoff) {
            Ok(answer) => answer,
            Err(other) if other.must_stop() => return Err(other.into()),
            Err(other) if defer(&mut pending, target, retried, &other) => {
                continue;
            }
            Err(other) => {
                failed += 1;
                done += 1;
                super::fetch::report_failed(&target.name, &other);
                continue;
            }
        };

        match target.read(&answer) {
            Ok((mut candidate, confidence)) => {
                let mut queried = target.known_mbid.clone();
                // Search results omit URL relationships. Read the matched
                // label by identifier before filing it, so this pass can
                // supply the Wikidata link needed for a summary immediately.
                if target.known_mbid.is_none() {
                    queried = Some(candidate.mbid.clone());
                    let url = format!(
                        "{}/label/{}?fmt=json&inc={}",
                        musicbrainz::WEB_SERVICE,
                        candidate.mbid,
                        musicbrainz::LABEL_INCLUDES
                    );
                    let detail = match ask_with_backoff(transport, &url, backoff) {
                        Ok(detail) => detail,
                        Err(why) if why.must_stop() => return Err(why.into()),
                        Err(why) => {
                            failed += 1;
                            super::fetch::report_failed(&target.name, &why);
                            done += 1;
                            continue;
                        }
                    };
                    match musicbrainz::label(&detail)
                        .filter(|found| musicbrainz::valid_id(&found.mbid))
                    {
                        Some(found) => {
                            // Keep the search confidence while recording the
                            // canonical identity confirmed by its exact lookup.
                            candidate.mbid = found.mbid;
                            candidate.facts = found.facts;
                        }
                        _ => {
                            failed += 1;
                            eprintln!(
                                "\r  {} {}: label lookup did not confirm the search result",
                                ui::red("×"),
                                ui::literal(&target.name)
                            );
                            done += 1;
                            continue;
                        }
                    }
                }
                let retained_review = super::fetch::continued_lookup_review(
                    held,
                    &target.entity,
                    &candidate.mbid,
                    queried.as_deref(),
                );
                candidate.facts.lookup_mbid = queried
                    .as_deref()
                    .filter(|id| {
                        musicbrainz::valid_id(id) && !musicbrainz::same_id(id, &candidate.mbid)
                    })
                    .map(str::to_string);
                if let Some(previous) = held.get(&target.entity, sources::MUSICBRAINZ)
                    && super::fetch::lookup_continues(previous, &candidate.mbid, queried.as_deref())
                    && let Facts::Label(facts) = &previous.facts
                {
                    candidate.facts.lookup_mbid = candidate
                        .facts
                        .lookup_mbid
                        .or_else(|| facts.lookup_mbid.clone());
                }
                held.set(SourceRecord {
                    key: target.entity.key.clone(),
                    source: sources::MUSICBRAINZ.to_string(),
                    source_id: Some(candidate.mbid),
                    fetched_at: clock::now_seconds(),
                    confidence,
                    facts: Facts::Label(candidate.facts),
                });
                if let Some(review) = retained_review {
                    held.set_review(review);
                }
                stored += 1;
                sources::save(held, path)?;
            }
            Err(why) => {
                refused += 1;
                eprintln!(
                    "\r  {} {}: {}",
                    ui::yellow("?"),
                    ui::literal(&target.name),
                    ui::literal(&super::fetch::refusal(&why))
                );
            }
        }
        done += 1;
    }
    println!();

    println!(
        "{} {stored} stored, {refused} left alone, {failed} failed",
        ui::green("→")
    );
    Ok(())
}

/// How many labels this pass would ask about, if it ran now.
pub fn waiting(catalog: &Catalog, held: &sources::Sources) -> usize {
    targets(catalog, held, &[], &super::fetch::EVERYTHING, false).len()
}

/// Labels worth asking about: named, in scope, and without a MusicBrainz
/// identifier of their own already on record.
fn targets(
    catalog: &Catalog,
    held: &sources::Sources,
    wanted: &[String],
    scope: &super::fetch::Scope,
    again: bool,
) -> Vec<Target> {
    let mut targets = Vec::new();
    let passive = known_mbids(catalog, held, &held.edition_sources(catalog));
    for label in &catalog.labels {
        if label.name.trim().is_empty() {
            continue;
        }
        if !super::fetch::reaches(wanted, &[label.name.as_str()]) {
            continue;
        }
        if !scope.has_label(&label.key) {
            continue;
        }
        let Some(entity) = EntityRef::of(catalog, EntityKind::Label, label.id) else {
            continue;
        };
        let previous = held.get(&entity, sources::MUSICBRAINZ);
        let exact = label
            .mbid
            .as_deref()
            .filter(|id| musicbrainz::valid_id(id))
            .or_else(|| passive.get(&label.key).and_then(Option::as_deref));
        if !again
            && previous.is_some_and(|record| {
                exact.is_none_or(|id| {
                    (record.matches_source_id(id)
                        || record
                            .musicbrainz_lookup_alias()
                            .is_some_and(|alias| musicbrainz::same_id(alias, id)))
                        && (record.confidence.is_certain() || held.review_for(record).is_some())
                })
            })
        {
            continue;
        }
        let lookup = exact
            .map(|id| (id.to_owned(), Confidence::Identified))
            .or_else(|| {
                let record = previous.filter(|record| held.is_trusted(catalog, record))?;
                let id = record
                    .source_id
                    .as_deref()
                    .filter(|id| musicbrainz::valid_id(id))?;
                Some((id.to_owned(), record.confidence))
            });
        let (known_mbid, lookup_confidence) = lookup
            .map_or((None, Confidence::Identified), |(id, confidence)| {
                (Some(id), confidence)
            });
        targets.push(Target {
            entity,
            name: label.name.clone(),
            known_mbid,
            lookup_confidence,
        });
    }
    targets
}

/// A label's own identifier, when its retained release credits agree.
///
/// Every release this catalog has looked up that named *this* label — by its
/// catalogue name key — must agree on one trusted identifier.
/// Conflicting label credits may name homonyms, so they require a search and
/// cannot manufacture identifier certainty from whichever release came first.
fn known_mbids(
    catalog: &Catalog,
    held: &sources::Sources,
    editions: &EditionSources<'_>,
) -> BTreeMap<String, Option<String>> {
    let ids = editions.iter().filter_map(|(id, record)| {
        if record.source != sources::MUSICBRAINZ {
            return None;
        }
        let Facts::Release(facts) = &record.facts else {
            return None;
        };
        let name = text::SearchText::new(facts.label.as_deref()?)?;
        let mbid = facts
            .label_mbid
            .as_deref()
            .filter(|id| musicbrainz::valid_id(id))?;
        if !held.is_trusted(catalog, record) {
            return None;
        }
        // A release group cannot prove that a label credit belongs to the
        // current pressing, even when the retained edition ID is missing.
        if let Some(local) = catalog
            .release(id)
            .and_then(|release| release.mbid.as_deref())
            .filter(|id| musicbrainz::valid_id(id))
            && !record.matches_edition(local)
        {
            return None;
        }
        Some((name.needle().to_owned(), mbid))
    });
    let mut labels: BTreeMap<String, Option<String>> = BTreeMap::new();
    for (name, mbid) in ids {
        labels
            .entry(name)
            .and_modify(|previous| {
                if previous
                    .as_deref()
                    .is_some_and(|id| !musicbrainz::same_id(id, mbid))
                {
                    *previous = None;
                }
            })
            .or_insert_with(|| Some(mbid.to_owned()));
    }
    labels
}

#[cfg(test)]
#[path = "labels_tests.rs"]
mod tests;
