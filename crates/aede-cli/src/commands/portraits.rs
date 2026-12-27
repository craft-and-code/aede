//! `fetch --portraits`: a picture of the artist or the band.
//!
//! For the web interface this library exists to feed one day: a shelf of
//! albums with no face beside any of them is not wrong, but it is not what
//! anybody actually wants to look at. This pass fills that gap the same way
//! `--covers` fills the one beside it — by asking a source that already has
//! the picture, and never by generating or guessing one.
//!
//! # Two sources, tried in that order, and never both
//!
//! [`wikipedia::portrait_file`] first: the `P18` image claim on the Wikidata
//! entity MusicBrainz already links every artist to, the same entity
//! `fetch --summaries` reads for prose. A Commons image carries a stated
//! licence, which is the property that makes it worth trying first.
//!
//! [`fanarttv`] second, and only where Wikidata has nothing: user-submitted,
//! with no licence Aède can state, so it is the fallback rather than the
//! first question. It needs a free key — see [`fanarttv::no_key`] — and
//! where none is set this pass simply does not ask it, and says so once.
//!
//! Whichever answers is what gets stored. `Sources::set` replaces a record
//! whole, and the two services are kept as two source names —
//! [`wikipedia::PORTRAIT_SOURCE`] and [`fanarttv::SOURCE`] — for exactly the
//! reason stated there: so that one being asked again never silently erases
//! what the other already found.
//!
//! # What concert photos and line-ups are not part of this
//!
//! Deliberately out of scope. Those are not a fact about the artist that a
//! source states once and Aède reads back — they are a curated choice, and
//! the interface this feeds will let somebody add their own. Fetching them
//! automatically would be answering a question nobody asked this pass.
//!
//! # Where the picture is written
//!
//! Beside the music, when the artist's answer is unambiguous: every album
//! [`aede_core::coverart::shared_artist_folder`] can find for them shares one parent, which is
//! the same folder `aede playlist --artists` already writes a discography
//! playlist into. It rides along with the user's own backup exactly as
//! `cover.jpg` does today — nothing about `aede backup` has to know it
//! exists.
//!
//! Everywhere else — a discography spread across more than one watched root,
//! an artist known only through compilations, credited on tracks that share
//! no album folder at all — guessing a destination is not something this
//! program does anywhere else, and it does not start here. The picture goes
//! into a per-artist folder under `assets/` in Aède's own data directory
//! instead, named by the MusicBrainz identifier so two artists that happen
//! to share a name never collide.
//!
//! The record in `sources.json` carries only the address it was downloaded
//! from — see [`aede_core::sources::Picture`] — because the file on disk is
//! what a viewer actually looks at, and re-fetching costs one request, not a
//! reason to duplicate the bytes into the attributed layer too.

// Compiled in every build, for the reason `fetch` is.
#![cfg_attr(not(feature = "fetch"), allow(dead_code))]

use std::path::{Path, PathBuf};

use aede_core::coverart::{self, ImageWriteError, Kind};
use aede_core::model::Catalog;
use aede_core::sources::{self, Facts, Picture, SourceRecord};
use aede_core::user::EntityRef;
use aede_core::{clock, fanarttv, wikipedia};

use crate::ui;

use super::Res;
use super::fetch::{Ask, Refusal, ask_bytes, ask_with_backoff, defer, queue};

/// The width asked of Commons for a downloaded portrait.
///
/// Large enough to look right as the face of an artist page, small enough
/// that a library of a few hundred names is a few hundred megabytes rather
/// than a few gigabytes — the same reasoning [`super::covers::DEFAULT_SIZE`]
/// is picked with, at a size suited to a portrait rather than a full sleeve.
const PORTRAIT_WIDTH: u32 = 800;

/// An artist to ask about, and where the picture would be written.
struct Target {
    entity: EntityRef,
    name: String,
    /// The Wikidata entity id, when it is still worth asking about: linked by
    /// MusicBrainz, and — unless `--full` — not already answered.
    ///
    /// Decided once, here, rather than re-read inside [`attempt`]: whether a
    /// source is worth trying is a fact about what `held` already says, and
    /// asking it twice — once to decide whether this artist is a target at
    /// all, once to decide whether to actually ask — is how the two would
    /// eventually disagree.
    wikidata_id: Option<String>,
    /// The MusicBrainz artist identifier, only when Fanart.tv is still worth
    /// asking: a key is set, and — unless `--full` — it has not already
    /// answered. `None` skips it exactly as an absent [`Target::wikidata_id`]
    /// skips Wikidata.
    fanarttv_mbid: Option<String>,
    /// The MusicBrainz artist identifier, kept on its own beside
    /// [`Target::fanarttv_mbid`] because it is also what names the artist's
    /// folder under `assets/`, whether or not Fanart.tv itself is asked.
    mbid: String,
    /// The folder the picture is written into — see the module doc for how
    /// it is chosen.
    destination: PathBuf,
}

/// What became of asking about one artist.
enum Outcome {
    /// A picture was found and is now on disk.
    Written { source: &'static str, url: String },
    /// A local portrait appeared before publication. Its provenance is unknown.
    Already,
    /// Asked, and nothing was found — everywhere it was still worth asking.
    Nothing {
        wikidata_asked: bool,
        fanarttv_asked: bool,
    },
}

#[cfg(feature = "fetch")]
fn contributor_targets(
    catalog: &Catalog,
    held: &sources::Sources,
    data_dir: &Path,
    asked: &super::fetch::Asked,
) -> std::collections::BTreeMap<String, String> {
    use aede_core::{contributor_portrait as portraits, musicbrainz};

    let mut targets = std::collections::BTreeMap::new();
    let mut consider = |id: String, name: String, aliases: &[String]| {
        if musicbrainz::valid_id(&id)
            && (super::fetch::reaches(asked.names, &[&name])
                || aliases
                    .iter()
                    .any(|alias| super::fetch::reaches(asked.names, &[alias])))
        {
            targets
                .entry(musicbrainz::id_key(&id).into_owned())
                .or_insert(name);
        }
    };
    for artist in aede_core::contributors::sourced(catalog, held) {
        if asked.scope.is_empty()
            || artist
                .release_ids
                .iter()
                .any(|&id| asked.scope.has_release(id))
            || artist.recording_ids.iter().any(|&id| {
                catalog
                    .tracks_of_recording(id)
                    .iter()
                    .any(|&track| asked.scope.has_track(track))
            })
        {
            consider(artist.mbid, artist.name, &artist.names);
        }
    }
    for link in held
        .membership_links(catalog)
        .into_iter()
        .filter(|link| link.trusted)
    {
        if catalog
            .artist(link.artist_id)
            .is_some_and(|artist| asked.scope.has_artist(&artist.key))
        {
            let member = link.membership;
            consider(member.mbid, member.name, member.credited_as.as_slice());
        }
    }
    let credited_artists: std::collections::BTreeSet<_> = catalog
        .credits
        .iter()
        .map(|credit| credit.artist_id)
        .collect();
    for artist in &catalog.artists {
        if !asked.scope.has_artist(&artist.key)
            || !catalog.releases_as_album_artist(artist.id).is_empty()
        {
            continue;
        }
        let mbid = artist.mbid.clone().or_else(|| {
            if !credited_artists.contains(&artist.id) {
                return None;
            }
            aede_core::label_logo::Identity::artist(catalog, held, artist.id)
                .and_then(|identity| identity.mbid)
        });
        if let Some(mbid) = mbid {
            consider(mbid, artist.name.clone(), &artist.aliases);
        }
    }
    targets.retain(|id, _| portraits::attribution(data_dir, id).is_none());
    targets
}

/// Fetch attributed Commons portraits for credited identities without relying on a name search.
#[cfg(feature = "fetch")]
pub(super) fn run_contributors(
    catalog: &Catalog,
    held: &sources::Sources,
    data_dir: &Path,
    asked: &super::fetch::Asked,
) -> Res {
    use aede_core::{contributor_portrait as portraits, http::Client, musicbrainz};
    let targets = contributor_targets(catalog, held, data_dir, asked);
    if targets.is_empty() {
        return Ok(());
    }
    println!("{}", ui::section("Attributed contributor portraits"));
    if super::fetch::asked_nothing(asked, &targets.values().cloned().collect::<Vec<_>>()) {
        return Ok(());
    }
    let mut client = Client::new(
        Client::identify(
            "Aede",
            env!("CARGO_PKG_VERSION"),
            env!("CARGO_PKG_REPOSITORY"),
        ),
        musicbrainz::REQUEST_INTERVAL,
    );
    let mut saved = 0;
    let mut absent = 0;
    let mut failed = 0;
    let total = targets.len();
    let report = |done, failed| {
        if std::env::var_os("AEDE_DELEGATED_CHILD").as_deref() == Some(std::ffi::OsStr::new("1")) {
            println!(
                "{}{done} {total} {failed}",
                aede_server::PORTRAIT_PROGRESS_PREFIX
            );
        }
    };
    report(0, 0);
    for (index, (mbid, name)) in targets.into_iter().enumerate() {
        match portraits::stored_attribution(data_dir, &mbid).and_then(|existing| {
            if existing.is_some() {
                return Ok(Some(false));
            }
            portraits::discover_filename(&mut client, &mbid, None)?
                .map(|filename| portraits::Download::fetch(&filename)?.publish(data_dir, &mbid))
                .transpose()
        }) {
            Ok(Some(written)) => saved += usize::from(written),
            Ok(None) => absent += 1,
            Err(error) => {
                super::fetch::report_failed(&name, &error);
                if error == aede_core::http::Error::Status(429).to_string()
                    || error == aede_core::http::Error::RateLimited.to_string()
                {
                    return Err(error.into());
                }
                failed += 1;
            }
        }
        report(index + 1, failed);
    }
    println!("  {saved} saved, {absent} without a linked portrait, {failed} failed");
    if failed != 0 {
        return Err(format!("{failed} contributor portrait lookups failed").into());
    }
    Ok(())
}

/// The pass.
pub fn run(
    catalog: &Catalog,
    transport: &mut dyn Ask,
    backoff: &[std::time::Duration],
    held: &mut sources::Sources,
    path: &Path,
    data_dir: &Path,
    fanarttv_key: Option<&str>,
    asked: &super::fetch::Asked,
) -> Res {
    let targets = targets(
        catalog,
        held,
        asked.names,
        asked.scope,
        data_dir,
        fanarttv_key,
        asked.again,
    );
    println!("{}", ui::section("Portraits"));
    if targets.is_empty() {
        super::fetch::print_nothing_to_ask(asked);
        return Ok(());
    }

    let least = targets.len() as u64 * wikipedia::REQUEST_INTERVAL.as_millis() as u64;
    println!(
        "  {}, one to four requests each, {} to {}",
        ui::plural(targets.len(), "artist"),
        ui::long_duration(least),
        ui::long_duration(least * 4)
    );
    println!(
        "  {}",
        ui::dim(
            "wikidata is asked first; fanart.tv only where it has nothing, \
             and only for an artist already asked",
        )
    );
    if fanarttv_key.is_none() {
        println!("  {}", ui::dim(&fanarttv::no_key()));
    }
    println!(
        "  {}",
        ui::dim(
            "written as artist.jpg or artist.png beside the music when every \
             album shares a folder, in assets/ otherwise; an artist that \
             already has one is never touched",
        )
    );

    if super::fetch::asked_nothing(
        asked,
        &targets.iter().map(|t| t.name.clone()).collect::<Vec<_>>(),
    ) {
        return Ok(());
    }

    let (mut written, mut already, mut none, mut failed) = (0usize, 0usize, 0usize, 0usize);
    let mut pending = queue(&targets);
    let mut done = 0usize;
    let total = targets.len();
    while let Some((target, retried)) = pending.pop_front() {
        print!("\r  asking: {}/{}", done + 1, total);
        let _ = std::io::Write::flush(&mut std::io::stdout());

        match attempt(transport, backoff, target, fanarttv_key) {
            Ok(outcome) => {
                if !matches!(&outcome, Outcome::Already) {
                    store(held, target, &outcome);
                    sources::save(held, path)?;
                }
                match &outcome {
                    Outcome::Written { .. } => written += 1,
                    Outcome::Already => already += 1,
                    Outcome::Nothing { .. } => none += 1,
                }
                done += 1;
            }
            Err(why) if why.must_stop() => return Err(why.into()),
            Err(why) if defer(&mut pending, target, retried, &why) => {
                continue;
            }
            Err(why) => {
                failed += 1;
                done += 1;
                super::fetch::report_failed(&target.name, &why);
            }
        }
    }
    println!();

    println!(
        "{} {written} written, {none} with no portrait found, {failed} failed",
        ui::green("→")
    );
    if already > 0 {
        println!(
            "  {}",
            ui::dim(&format!(
                "{} already had a picture on disk, placed by hand or by an \
                 interrupted run — the existing image was kept",
                ui::plural(already, "artist")
            ))
        );
    }
    if written > 0 {
        println!(
            "  {}",
            ui::dim(
                "aede scan picks up the ones written beside the music — nothing \
                     registers a file, the scan finds it"
            )
        );
    }
    Ok(())
}

/// Asks about one artist, in order, and writes the picture if one turns up.
///
/// A single function rather than a state machine so that a retry — the
/// `Refusal` bubbling out of any request below, when it is worth deferring —
/// simply redoes the whole thing on the next pass through the queue, exactly
/// as `fetch --covers` retries its own first request. One extra ask on the
/// rare retried artist costs far less than the bookkeeping needed to resume
/// midway through.
fn attempt(
    transport: &mut dyn Ask,
    backoff: &[std::time::Duration],
    target: &Target,
    fanarttv_key: Option<&str>,
) -> Result<Outcome, Refusal> {
    let wikidata_asked = target.wikidata_id.is_some();
    if let Some(id) = &target.wikidata_id {
        let doc = match ask_with_backoff(transport, &wikipedia::entity_data_url(id), backoff) {
            Ok(doc) => Some(doc),
            // A entity id MusicBrainz linked to should exist; if Wikidata
            // says otherwise, that is the same "asked, and there is
            // nothing" answer as a claim with no image in it.
            Err(Refusal::Missing) => None,
            Err(why) => return Err(why),
        };
        if let Some(response) = &doc {
            wikipedia::validate_portrait(response, id)
                .map_err(|why| Refusal::Failed(why.into()))?;
        }
        if let Some(file) = doc
            .as_ref()
            .and_then(|doc| wikipedia::portrait_file(doc, id))
        {
            let thumbnail = wikipedia::commons_file_url(&file, PORTRAIT_WIDTH);
            let written = match ask_bytes(transport, &thumbnail, backoff) {
                Ok(bytes) => match write(target, &bytes) {
                    Err(ImageWriteError::InvalidImage(_)) => None,
                    result => Some(result),
                },
                Err(Refusal::Missing) => None,
                Err(why) => return Err(why),
            };
            let (written, url) = match written {
                Some(result) => (result, thumbnail),
                None => {
                    let original = wikipedia::commons_original_file_url(&file);
                    let bytes = ask_bytes(transport, &original, backoff)?;
                    (write(target, &bytes), original)
                }
            };
            return portrait_outcome(written, wikipedia::PORTRAIT_SOURCE, url);
        }
    }

    let fanarttv_asked = target.fanarttv_mbid.is_some();
    if let Some(mbid) = &target.fanarttv_mbid {
        // `fanarttv_mbid` is only ever set when [`targets`] already found a
        // key, so this is never reached with none — but the URL still needs
        // the key itself, not just the fact that one exists.
        let key = fanarttv_key.expect("a key, since fanarttv_mbid was set from one");
        let doc = match ask_with_backoff(transport, &fanarttv::lookup_url(mbid, key), backoff) {
            // The service answers `404` for an artist it holds nothing of,
            // which is a real answer, not a failure — the same distinction
            // `fetch --covers` reads out of the same status for the archive.
            Ok(doc) => Some(doc),
            Err(Refusal::Missing) => None,
            Err(why) => return Err(why),
        };
        if let Some(response) = &doc {
            fanarttv::artist_response(response, mbid).map_err(Refusal::Failed)?;
        }
        if let Some(url) = doc.as_ref().and_then(fanarttv::portrait_url) {
            let bytes = ask_bytes(transport, &url, backoff)?;
            return portrait_outcome(write(target, &bytes), fanarttv::SOURCE, url);
        }
    }

    Ok(Outcome::Nothing {
        wikidata_asked,
        fanarttv_asked,
    })
}

fn portrait_outcome(
    written: Result<bool, ImageWriteError>,
    source: &'static str,
    url: String,
) -> Result<Outcome, Refusal> {
    match written {
        Ok(true) => Ok(Outcome::Written { source, url }),
        Ok(false) => Ok(Outcome::Already),
        Err(why) => Err(Refusal::Failed(why.into_message())),
    }
}

/// Writes the picture into the target's folder, unless one is already there.
///
/// The general-purpose writer this program keeps for every image it puts
/// into somebody's library — see [`coverart::write_image`] — carrying both of
/// its guards: the bytes are validated, and nothing already there is ever
/// overwritten. `true` means this call is the one that wrote it.
fn write(target: &Target, bytes: &[u8]) -> Result<bool, ImageWriteError> {
    coverart::write_image_checked(&target.destination, Kind::Artist, (0, 1), bytes)
        .map(|written| matches!(written, coverart::Written::New(_)))
}

/// Files what was found, including when that was nothing.
///
/// A record with no picture is not wasted, for the same reason `--summaries`
/// keeps one with an empty prose: "asked, and there is nothing" is what
/// keeps the next run from asking again. Only the sources actually asked get
/// a record — Fanart.tv is never marked "asked" for an artist Wikidata
/// already answered, because it never was.
fn store(held: &mut sources::Sources, target: &Target, outcome: &Outcome) {
    let mut file = |source: &str, portrait: Option<Picture>| {
        held.set(SourceRecord {
            key: target.entity.key.clone(),
            source: source.to_string(),
            source_id: if source == wikipedia::PORTRAIT_SOURCE {
                target.wikidata_id.clone()
            } else {
                Some(target.mbid.clone())
            },
            fetched_at: clock::now_seconds(),
            // Both sources are reached by identifier — the Wikidata entity
            // MusicBrainz links to, the artist's own MusicBrainz id — never
            // by matching a name, so nothing stored here is ever a guess.
            confidence: sources::Confidence::Identified,
            facts: Facts::Artist(sources::ArtistFacts {
                portrait,
                ..Default::default()
            }),
        });
    };
    match outcome {
        Outcome::Written { source, url } => file(source, Some(Picture { url: url.clone() })),
        Outcome::Already => {}
        Outcome::Nothing {
            wikidata_asked,
            fanarttv_asked,
        } => {
            if *wikidata_asked {
                file(wikipedia::PORTRAIT_SOURCE, None);
            }
            if *fanarttv_asked {
                file(fanarttv::SOURCE, None);
            }
        }
    }
}

/// How many artists this pass would ask about, if it ran now.
///
/// The same function as the walk, counted rather than re-derived — see
/// [`super::summaries::waiting`] for why that discipline matters here too.
/// Takes the Fanart.tv key for the same reason `run` does: an artist only
/// Fanart.tv could still answer for is not "waiting" while no key is set.
pub fn waiting(
    catalog: &Catalog,
    held: &sources::Sources,
    data_dir: &Path,
    fanarttv_key: Option<&str>,
) -> usize {
    targets(
        catalog,
        held,
        &[],
        &super::fetch::EVERYTHING,
        data_dir,
        fanarttv_key,
        false,
    )
    .len()
}

/// Who to ask about: artists MusicBrainz answered, that have not already got
/// a picture and have not already been asked everywhere they could be.
fn targets(
    catalog: &Catalog,
    held: &sources::Sources,
    wanted: &[String],
    scope: &super::fetch::Scope,
    data_dir: &Path,
    fanarttv_key: Option<&str>,
    again: bool,
) -> Vec<Target> {
    let releases_by_artist = super::releases_by_album_artist(catalog);

    let mut targets = Vec::new();
    for (entity, artist_row, artist, mbid) in
        super::fetch::artist_image_candidates(catalog, held, wanted, scope)
    {
        let mbid = mbid.as_str();
        let linked = artist.wikidata.as_deref().and_then(wikipedia::entity_id);

        // Reuse completed absences for their exact provider identity. Positive
        // receipts stay eligible until the disk check confirms an image is
        // still present; a missing Fanart.tv key cannot enable its requests.
        let wikidata_id = linked.filter(|id| {
            again
                || (!super::fetch::has_rejected_source(
                    held,
                    &entity,
                    wikipedia::PORTRAIT_SOURCE,
                    id,
                ) && (!super::fetch::has_source_answer(
                    held,
                    &entity,
                    wikipedia::PORTRAIT_SOURCE,
                    id,
                ) || has_source_portrait(held, &entity, wikipedia::PORTRAIT_SOURCE, id)))
        });
        let fanarttv_mbid = fanarttv_key
            .filter(|_| {
                again
                    || ([
                        fanarttv::SOURCE,
                        fanarttv::PORTRAIT_ARTWORK_SOURCE,
                        fanarttv::ARTWORK_SOURCE,
                    ]
                    .into_iter()
                    .all(|source| !super::fetch::has_rejected_source(held, &entity, source, mbid))
                        && (!super::fetch::has_source_answer(
                            held,
                            &entity,
                            fanarttv::SOURCE,
                            mbid,
                        ) || has_source_portrait(held, &entity, fanarttv::SOURCE, mbid)))
            })
            .map(|_| mbid.to_string());
        if wikidata_id.is_none() && fanarttv_mbid.is_none() {
            continue;
        }

        let Some(destination) = super::artist_artwork_destination(
            catalog,
            releases_by_artist
                .get(&artist_row.id)
                .map(Vec::as_slice)
                .unwrap_or_default(),
            data_dir,
            mbid,
        ) else {
            continue;
        };
        if coverart::exists_beside(&destination, Kind::Artist)
            || coverart::artist_source_folders(catalog, held, artist_row.id, data_dir)
                .iter()
                .any(|folder| coverart::exists_beside(folder, Kind::Artist))
        {
            continue;
        }

        targets.push(Target {
            entity,
            name: artist_row.name.clone(),
            wikidata_id,
            fanarttv_mbid,
            mbid: mbid.to_string(),
            destination,
        });
    }
    targets
}

/// A positive receipt permits recovery if the current disk check finds no image.
/// A completed absence remains cached for its exact provider identity.
fn has_source_portrait(
    held: &sources::Sources,
    entity: &EntityRef,
    source: &str,
    identity: &str,
) -> bool {
    held.get(entity, source).is_some_and(|record| {
        record.matches_source_id(identity)
            && matches!(&record.facts, Facts::Artist(artist) if artist.portrait.is_some())
            && held
                .review_for(record)
                .is_none_or(|review| review.decision != sources::ReviewDecision::Rejected)
    })
}

#[cfg(test)]
#[path = "portraits_tests.rs"]
mod tests;
