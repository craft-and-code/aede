//! `fetch --logos`: an artist's mark, not their face.
//!
//! For the same web interface `--portraits` exists to feed: a logo reads
//! differently from a photograph, and a shelf display benefits from having
//! both, the artist's own mark beside the picture of them. This pass fills
//! that gap the same way `--portraits` fills its own — by asking a source
//! that already has the image, and never by generating or guessing one.
//!
//! # One source, and no alternative to try first
//!
//! Unlike a portrait, which Wikidata may already hold under a stated
//! licence, no source Aède otherwise reads carries an artist's logo at all —
//! there is nothing to try before [`fanarttv`], so this pass asks it
//! directly, wherever a key is set.
//!
//! [`fanarttv::logo_url`] prefers `hdmusiclogo`; only where an artist has
//! none does it fall back to `musiclogo` — the two are the same submissions
//! at two resolutions, not two pools to choose the more liked from.
//!
//! The record is written under [`fanarttv::LOGO_SOURCE`], never
//! [`fanarttv::SOURCE`]: the same request also answers `--portraits`, and a
//! shared name would mean whichever pass ran second erased what the other
//! had found — see [`fanarttv::LOGO_SOURCE`] for the reasoning in full.
//!
//! # Where the logo is written
//!
//! The same folder a portrait would go into — see the module doc on
//! [`super::portraits`] for how it is chosen — distinguished by filename
//! rather than by a folder of its own: `logo.jpg`/`logo.png` beside
//! `artist.jpg`/`artist.png`, never colliding with it.
//!
//! The record in `sources.json` carries only the address it was downloaded
//! from — see [`aede_core::sources::Picture`] — for the same reason
//! `--portraits` keeps just the address: the file on disk is what a viewer
//! looks at, and re-fetching costs one request, not a reason to duplicate the
//! bytes into the attributed layer too.
//!
//! # Banners
//!
//! `--banners` rides the very same answer: [`fanarttv::banner_url`] is read
//! out of the response already fetched for the logo, never a second request
//! for one artist. Disk presence avoids replacing an existing banner, while a
//! separate completion record remembers a valid answer with none available.
//! An artist that already has a logo is still asked when `--banners` wants a
//! banner whose family has not yet completed.
//!
//! # Complete Fanart.tv artwork
//!
//! `--fanart` widens this pass without adding a second metadata request. It
//! keeps the best portrait and banner, a 4K background whenever that pool is
//! non-empty (1080p otherwise), and the cover plus one cdART image per disc
//! for every local album identified by release-group MBID. Album images live
//! in the album's `artwork/` folder; artist images share the artist target
//! folder above. Separate completion records for every image family make an
//! installation which ran the older logo-only pass eligible once, while
//! allowing a later run to ask for a family that was previously excluded.

// Compiled in every build, for the reason `fetch` is.
#![cfg_attr(not(feature = "fetch"), allow(dead_code))]

use std::path::{Path, PathBuf};

use aede_core::coverart::{self, Kind};
use aede_core::model::{Catalog, EntityKind};
use aede_core::sources::{
    self, Facts, LabelFacts, MusicBrainzReleaseIdentity, Picture, ReleaseFacts, SourceRecord,
};
use aede_core::user::EntityRef;
use aede_core::{clock, fanarttv};

use crate::ui;

use super::Res;
use super::fetch::{Ask, FanartOptions, Refusal, ask_bytes, ask_with_backoff, defer, queue};

/// An artist to ask about, and where the logo would be written.
struct Target {
    entity: EntityRef,
    name: String,
    /// The MusicBrainz artist identifier: what the lookup is made by, and
    /// what names the artist's folder under `assets/` when no shared folder
    /// exists.
    mbid: String,
    /// The folder the logo is written into — see the module doc for how it
    /// is chosen.
    destination: PathBuf,
    /// Local albums belonging to this artist, paired with their release-group
    /// identifiers so the album section of the same response can be used.
    albums: Vec<AlbumTarget>,
}

struct AlbumTarget {
    entity: EntityRef,
    release_group: String,
    destination: PathBuf,
    cover_allowed: bool,
    cdart_allowed: bool,
}

/// A record label already identified by MusicBrainz, and the assets folder
/// which can hold its logo without guessing which album folder represents it.
struct LabelTarget {
    entity: EntityRef,
    name: String,
    mbid: String,
    destination: PathBuf,
}

/// What became of asking about one artist.
enum Outcome {
    /// A logo was found and is now on disk.
    Written {
        url: String,
        /// `false` when a file was already there — written by a previous,
        /// interrupted run, or dropped in by hand — in which case nothing
        /// was downloaded twice, only recorded.
        new: bool,
    },
    /// Asked, and nothing was found.
    Nothing,
}

#[derive(Default)]
struct ExtraReport {
    written: usize,
    failed: Vec<String>,
}

fn excluded_names(selected: FanartOptions) -> Vec<&'static str> {
    [
        (!selected.logo, "logo"),
        (!selected.label_logo, "label logo"),
        (!selected.portrait, "portrait"),
        (!selected.background, "background"),
        (!selected.banner, "banner"),
        (!selected.album_cover, "album cover"),
        (!selected.cdart, "cdART"),
    ]
    .into_iter()
    .filter_map(|(excluded, name)| excluded.then_some(name))
    .collect()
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
    println!(
        "{}",
        ui::section(if asked.fanart.all {
            "Fanart.tv artwork"
        } else {
            "Logos"
        })
    );
    let Some(key) = fanarttv_key else {
        // Unlike a portrait, a logo has no Wikidata fallback — a missing key
        // does not narrow what this pass can do, it is the whole of it.
        println!(
            "  {}",
            ui::dim(
                "fanart.tv is the only source for a logo, so a missing key leaves every artist unasked"
            )
        );
        println!("  {}", ui::dim(&fanarttv::no_key()));
        return Ok(());
    };

    // Labels have no folder of their own. Once `fetch --labels` has established
    // their MusicBrainz id, Fanart.tv can answer them just as certainly as an
    // artist; their images live in the stable per-label assets directory.
    if asked.fanart.label_logo {
        run_label_logos(
            catalog, transport, backoff, held, path, data_dir, key, asked,
        )?;
    }

    let targets = targets(
        catalog,
        held,
        asked.names,
        asked.scope,
        data_dir,
        asked.again,
        asked.fanart,
    );
    if targets.is_empty() {
        super::fetch::print_nothing_to_ask(asked);
        return Ok(());
    }

    let least = targets.len() as u64 * fanarttv::REQUEST_INTERVAL.as_millis() as u64;
    match asked.fanart.all {
        true => println!(
            "  {}, one metadata request each plus the images found, at least {}",
            ui::plural(targets.len(), "artist"),
            ui::long_duration(least)
        ),
        false => println!(
            "  {}, one to two requests each, {} to {}",
            ui::plural(targets.len(), "artist"),
            ui::long_duration(least),
            ui::long_duration(least * 2)
        ),
    }
    if asked.fanart.logo {
        println!(
            "  {}",
            ui::dim(
                "written as logo.jpg or logo.png beside the music when every \
                 album shares a folder, in assets/ otherwise; an artist that \
                 already has one is never touched",
            )
        );
    }
    if asked.fanart.banner && !asked.fanart.all {
        println!(
            "  {}",
            ui::dim(
                "--banners: a wide banner.jpg or banner.png goes into the \
                 same folder, read from the very answer already fetched \
                 for the logo; a folder that has one is not asked about \
                 again",
            )
        );
    }
    if asked.fanart.all {
        let excluded = excluded_names(asked.fanart);
        println!(
            "  {}",
            ui::dim(&match excluded.is_empty() {
                true => "--fanart: every available image family is enabled".to_string(),
                false => format!("--fanart: excluded {}", excluded.join(", ")),
            })
        );
    }

    if super::fetch::asked_nothing(
        asked,
        &targets.iter().map(|t| t.name.clone()).collect::<Vec<_>>(),
    ) {
        return Ok(());
    }

    let (mut written, mut already, mut none, mut failed) = (0usize, 0usize, 0usize, 0usize);
    let mut extras_written = 0usize;
    let mut pending = queue(&targets);
    let mut done = 0usize;
    let total = targets.len();
    while let Some((target, retried)) = pending.pop_front() {
        print!("\r  asking: {}/{}", done + 1, total);
        let _ = std::io::Write::flush(&mut std::io::stdout());

        let selected = allowed_artist_options(
            held,
            &target.entity,
            &target.mbid,
            asked.again,
            asked.fanart,
        );
        // A later logo failure cannot erase files or errors from earlier families.
        let mut extras = ExtraReport::default();
        let result = attempt(transport, backoff, target, key, selected, &mut extras);
        let extras_complete = extras.failed.is_empty();
        extras_written += extras.written;
        for why in extras.failed {
            failed += 1;
            super::fetch::report_failed(&format!("{} (artwork)", target.name), &why);
        }
        match result {
            Ok(outcome) => {
                if let Some(outcome) = &outcome {
                    store(held, target, outcome);
                }
                if extras_complete {
                    store_artwork(held, target, selected);
                }
                sources::save(held, path)?;
                match outcome {
                    Some(Outcome::Written { new: true, .. }) => written += 1,
                    Some(Outcome::Written { new: false, .. }) => already += 1,
                    Some(Outcome::Nothing) => none += 1,
                    None => {}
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

    let has_extras = asked.fanart.banner
        || asked.fanart.portrait
        || asked.fanart.background
        || asked.fanart.album_cover
        || asked.fanart.cdart;
    match (asked.fanart.logo, has_extras) {
        (true, true) => println!(
            "{} {written} logos, {extras_written} other images, {none} with \
             no logo found, {failed} failed",
            ui::green("→")
        ),
        (true, false) => println!(
            "{} {written} written, {none} with no logo found, {failed} failed",
            ui::green("→")
        ),
        (false, true) => println!(
            "{} {extras_written} images written, {failed} failed",
            ui::green("→")
        ),
        (false, false) => {}
    }
    if already > 0 {
        println!(
            "  {}",
            ui::dim(&format!(
                "{} already had a logo on disk, placed by hand or by an \
                 interrupted run — nothing was downloaded twice",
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

/// Asks about one artist and writes the logo if one turns up.
///
/// A single function rather than a state machine, for the same reason
/// `portraits::attempt` is one: a retry simply redoes the whole thing on the
/// next pass through the queue.
///
/// Every selected artist image is read from the same metadata answer. Image
/// download failures travel back separately from [`Outcome`] so a failure on
/// one optional family never costs the logo this attempt can still write.
fn attempt(
    transport: &mut dyn Ask,
    backoff: &[std::time::Duration],
    target: &Target,
    key: &str,
    selected: FanartOptions,
    extras: &mut ExtraReport,
) -> Result<Option<Outcome>, Refusal> {
    let doc = match ask_with_backoff(transport, &fanarttv::lookup_url(&target.mbid, key), backoff) {
        // The service answers `404` for an artist it holds nothing of, which
        // is a real answer, not a failure — the same distinction
        // `fetch --portraits` reads out of the same status for Fanart.tv.
        Ok(doc) => Some(doc),
        Err(Refusal::Missing) => None,
        Err(why) => return Err(why),
    };
    if let Some(response) = &doc {
        fanarttv::artist_response(response, &target.mbid).map_err(Refusal::Failed)?;
    }

    if let Some(response) = &doc {
        if selected.banner {
            fetch_extra(
                transport,
                backoff,
                target,
                Kind::Banner,
                fanarttv::banner_url(response),
                extras,
            )?;
        }
        if selected.background {
            fetch_extra(
                transport,
                backoff,
                target,
                Kind::Background,
                fanarttv::background_url(response),
                extras,
            )?;
        }
        if selected.portrait {
            fetch_extra(
                transport,
                backoff,
                target,
                Kind::Artist,
                fanarttv::portrait_url(response),
                extras,
            )?;
        }
        if selected.album_cover || selected.cdart {
            fetch_album_artwork(transport, backoff, target, response, selected, extras)?;
        }
    }

    if !selected.logo {
        return Ok(None);
    }
    if let Some(url) = doc.as_ref().and_then(fanarttv::logo_url) {
        if coverart::exists_beside(&target.destination, Kind::Logo) {
            return Ok(Some(Outcome::Written { url, new: false }));
        }
        let bytes = ask_bytes(transport, &url, backoff)?;
        let new = write(target, Kind::Logo, &bytes)?;
        return Ok(Some(Outcome::Written { url, new }));
    }
    Ok(Some(Outcome::Nothing))
}

fn fetch_extra(
    transport: &mut dyn Ask,
    backoff: &[std::time::Duration],
    target: &Target,
    kind: Kind,
    url: Option<String>,
    report: &mut ExtraReport,
) -> Result<(), Refusal> {
    let Some(url) = url else { return Ok(()) };
    if coverart::exists_beside(&target.destination, kind) {
        return Ok(());
    }
    let result = ask_bytes(transport, &url, backoff).and_then(|bytes| write(target, kind, &bytes));
    match result {
        Ok(true) => report.written += 1,
        Ok(false) => {}
        Err(why) if why.must_stop() => return Err(why),
        Err(why) => report.failed.push(why.to_string()),
    }
    Ok(())
}

fn fetch_album_artwork(
    transport: &mut dyn Ask,
    backoff: &[std::time::Duration],
    target: &Target,
    response: &aede_core::json::Json,
    selected: FanartOptions,
    report: &mut ExtraReport,
) -> Result<(), Refusal> {
    for album in &target.albums {
        let Some(artwork) = fanarttv::album_artwork(response, &album.release_group) else {
            continue;
        };
        let folder = coverart::extras_in(&album.destination);
        let mut images = Vec::new();
        if selected.album_cover
            && album.cover_allowed
            && aede_core::scan::cover_in(&album.destination).is_none()
            && let Some(cover) = artwork.cover
        {
            images.push((Kind::Front, cover, (0, 1)));
        }
        if selected.cdart && album.cdart_allowed {
            let last_disc = artwork.discs.last().map_or(1, |(disc, _)| *disc) as usize;
            images.extend(
                artwork
                    .discs
                    .into_iter()
                    .map(|(disc, url)| (Kind::Media, url, (disc as usize - 1, last_disc))),
            );
        }
        for (kind, url, position) in images {
            if coverart::exists_image(&folder, kind, position) {
                continue;
            }
            let result = ask_bytes(transport, &url, backoff).and_then(|bytes| {
                coverart::write_image(&folder, kind, position, &bytes)
                    .map(|written| matches!(written, coverart::Written::New(_)))
                    .map_err(Refusal::Failed)
            });
            match result {
                Ok(true) => report.written += 1,
                Ok(false) => {}
                Err(why) if why.must_stop() => return Err(why),
                Err(why) => report.failed.push(why.to_string()),
            }
        }
    }
    Ok(())
}

/// Writes an image into the target's folder, unless one of that kind is
/// already there.
///
/// The general-purpose writer this program keeps for every image it puts
/// into somebody's library — see [`coverart::write_image`] — carrying both of
/// its guards: the bytes are validated, and nothing already there is ever
/// overwritten. `true` means this call is the one that wrote it.
fn write(target: &Target, kind: Kind, bytes: &[u8]) -> Result<bool, Refusal> {
    match coverart::write_image(&target.destination, kind, (0, 1), bytes) {
        Ok(coverart::Written::New(_)) => Ok(true),
        Ok(coverart::Written::Already(_)) => Ok(false),
        Err(why) => Err(Refusal::Failed(why)),
    }
}

/// Files what was found, including when that was nothing.
///
/// A record with no logo is not wasted, for the same reason `--portraits`
/// keeps one with nothing found: "asked, and there is nothing" is what keeps
/// the next run from asking again.
fn store(held: &mut sources::Sources, target: &Target, outcome: &Outcome) {
    let logo = match outcome {
        Outcome::Written { url, .. } => Some(Picture { url: url.clone() }),
        Outcome::Nothing => None,
    };
    held.set(SourceRecord {
        key: target.entity.key.clone(),
        source: fanarttv::LOGO_SOURCE.to_string(),
        source_id: Some(target.mbid.clone()),
        fetched_at: clock::now_seconds(),
        // Reached by identifier — the artist's own MusicBrainz id — never by
        // matching a name, so nothing stored here is ever a guess.
        confidence: sources::Confidence::Identified,
        facts: Facts::Artist(sources::ArtistFacts {
            logo,
            ..Default::default()
        }),
    });
}

fn store_artwork(held: &mut sources::Sources, target: &Target, selected: FanartOptions) {
    let now = clock::now_seconds();
    for source in [
        selected
            .portrait
            .then_some(fanarttv::PORTRAIT_ARTWORK_SOURCE),
        selected.background.then_some(fanarttv::BACKGROUND_SOURCE),
        selected.banner.then_some(fanarttv::BANNER_SOURCE),
    ]
    .into_iter()
    .flatten()
    {
        held.set(SourceRecord {
            key: target.entity.key.clone(),
            source: source.to_string(),
            source_id: Some(target.mbid.clone()),
            fetched_at: now,
            confidence: sources::Confidence::Identified,
            facts: Facts::Artist(Default::default()),
        });
    }
    for album in &target.albums {
        for source in [
            (selected.album_cover && album.cover_allowed).then_some(fanarttv::ALBUM_COVER_SOURCE),
            (selected.cdart && album.cdart_allowed).then_some(fanarttv::CDART_SOURCE),
        ]
        .into_iter()
        .flatten()
        {
            held.set(SourceRecord {
                key: album.entity.key.clone(),
                source: source.to_string(),
                source_id: Some(album.release_group.clone()),
                fetched_at: now,
                confidence: sources::Confidence::Identified,
                facts: Facts::Release(ReleaseFacts::default()),
            });
        }
    }
}

/// How many artists this pass would ask about, if it ran now.
///
/// The same function as the walk, counted rather than re-derived — see
/// [`super::summaries::waiting`] for why that discipline matters here too.
/// `None` for the key answers zero without walking anything: with no key
/// there is nothing this pass could ever ask.
pub fn waiting(
    catalog: &Catalog,
    held: &sources::Sources,
    data_dir: &Path,
    fanarttv_key: Option<&str>,
) -> usize {
    if fanarttv_key.is_none() {
        return 0;
    }
    // `--banners` narrows nothing this counts — an artist a `--banners` run
    // would still visit for the logo alone is already counted, the same way
    // `covers::waiting` never asks about `--images`.
    targets(
        catalog,
        held,
        &[],
        &super::fetch::EVERYTHING,
        data_dir,
        false,
        FanartOptions {
            logo: true,
            label_logo: true,
            ..FanartOptions::default()
        },
    )
    .len()
}

/// Who to ask about: artists MusicBrainz answered, that are missing either
/// the logo or — when `--banners` was given — the banner.
fn targets(
    catalog: &Catalog,
    held: &sources::Sources,
    wanted: &[String],
    scope: &super::fetch::Scope,
    data_dir: &Path,
    again: bool,
    selected: FanartOptions,
) -> Vec<Target> {
    let releases_by_artist = super::releases_by_album_artist(catalog);

    let mut targets = Vec::new();
    for (entity, artist_row, _, mbid) in
        super::fetch::artist_image_candidates(catalog, held, wanted, scope)
    {
        let mbid = mbid.as_str();

        // Computed before the skip decision, not after: whether a banner is
        // still wanted is a question about this very folder, the same
        // ordering `covers::survey` uses for `--images`.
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

        let albums = releases_by_artist
            .get(&artist_row.id)
            .into_iter()
            .flat_map(|releases| releases.iter().copied())
            .filter(|release| scope.has_release(release.id))
            .filter_map(|release| {
                let album_entity = EntityRef::of(catalog, EntityKind::Release, release.id)?;
                let release_group = release
                    .release_group_mbid
                    .clone()
                    .filter(|id| aede_core::musicbrainz::valid_id(id))
                    .or_else(|| {
                        held.get(&album_entity, sources::MUSICBRAINZ)
                            .filter(|record| held.is_trusted(catalog, record))
                            .and_then(SourceRecord::musicbrainz_release_identity)
                            .and_then(|identity| match identity {
                                MusicBrainzReleaseIdentity::ReleaseGroup(group)
                                    if aede_core::musicbrainz::valid_id(group) =>
                                {
                                    Some(group.to_string())
                                }
                                _ => None,
                            })
                    })?;
                Some(AlbumTarget {
                    cover_allowed: family_allowed(
                        held,
                        &album_entity,
                        fanarttv::ALBUM_COVER_SOURCE,
                        &release_group,
                        again,
                    ),
                    cdart_allowed: family_allowed(
                        held,
                        &album_entity,
                        fanarttv::CDART_SOURCE,
                        &release_group,
                        again,
                    ),
                    entity: album_entity,
                    release_group,
                    destination: PathBuf::from(&release.folder),
                })
            })
            .collect::<Vec<_>>();

        let legacy_complete =
            super::fetch::has_source_answer(held, &entity, fanarttv::ARTWORK_SOURCE, mbid);
        let missing_known_logo = !coverart::exists_beside(&destination, Kind::Logo)
            && held
                .get(&entity, fanarttv::LOGO_SOURCE)
                .is_some_and(|record| {
                    record.matches_source_id(mbid)
                        && matches!(&record.facts, Facts::Artist(facts) if facts.logo.is_some())
                });
        let selected = allowed_artist_options(held, &entity, mbid, again, selected);
        let needs_logo = selected.logo
            && (again
                || missing_known_logo
                || !super::fetch::has_source_answer(held, &entity, fanarttv::LOGO_SOURCE, mbid));
        let needs_artist_art = [
            (selected.portrait, fanarttv::PORTRAIT_ARTWORK_SOURCE),
            (selected.background, fanarttv::BACKGROUND_SOURCE),
            (selected.banner, fanarttv::BANNER_SOURCE),
        ]
        .into_iter()
        .any(|(wanted, source)| {
            let already_on_disk = source == fanarttv::BANNER_SOURCE
                && coverart::exists_beside(&destination, Kind::Banner);
            wanted
                && (again
                    || (!legacy_complete
                        && !already_on_disk
                        && !super::fetch::has_source_answer(held, &entity, source, mbid)))
        });
        let needs_album_art = albums.iter().any(|album| {
            let legacy = super::fetch::has_source_answer(
                held,
                &album.entity,
                fanarttv::ARTWORK_SOURCE,
                &album.release_group,
            );
            [
                (
                    selected.album_cover && album.cover_allowed,
                    fanarttv::ALBUM_COVER_SOURCE,
                ),
                (
                    selected.cdart && album.cdart_allowed,
                    fanarttv::CDART_SOURCE,
                ),
            ]
            .into_iter()
            .any(|(wanted, source)| {
                wanted
                    && (again
                        || (!legacy
                            && !super::fetch::has_source_answer(
                                held,
                                &album.entity,
                                source,
                                &album.release_group,
                            )))
            })
        });
        if !needs_logo && !needs_artist_art && !needs_album_art {
            continue;
        }

        targets.push(Target {
            entity,
            name: artist_row.name.clone(),
            mbid: mbid.to_string(),
            destination,
            albums,
        });
    }
    targets
}

// Every entry point respects the decision for the same image family and identity.
fn family_allowed(
    held: &sources::Sources,
    entity: &EntityRef,
    source: &str,
    mbid: &str,
    again: bool,
) -> bool {
    let rejected = |source| super::fetch::has_rejected_source(held, entity, source, mbid);
    again
        || (!rejected(source)
            && (source == fanarttv::LOGO_SOURCE || !rejected(fanarttv::ARTWORK_SOURCE)))
}

fn allowed_artist_options(
    held: &sources::Sources,
    entity: &EntityRef,
    mbid: &str,
    again: bool,
    selected: FanartOptions,
) -> FanartOptions {
    let allowed = |source| family_allowed(held, entity, source, mbid, again);
    FanartOptions {
        logo: selected.logo && allowed(fanarttv::LOGO_SOURCE),
        banner: selected.banner && allowed(fanarttv::BANNER_SOURCE),
        background: selected.background && allowed(fanarttv::BACKGROUND_SOURCE),
        portrait: selected.portrait
            && allowed(fanarttv::PORTRAIT_ARTWORK_SOURCE)
            && allowed(fanarttv::SOURCE),
        ..selected
    }
}

/// Downloads logos for labels that `fetch --labels` has already identified.
#[allow(clippy::too_many_arguments)]
fn run_label_logos(
    catalog: &Catalog,
    transport: &mut dyn Ask,
    backoff: &[std::time::Duration],
    held: &mut sources::Sources,
    path: &Path,
    data_dir: &Path,
    key: &str,
    asked: &super::fetch::Asked,
) -> Res {
    let targets = label_targets(
        catalog,
        held,
        asked.names,
        asked.scope,
        data_dir,
        asked.again,
    );
    if targets.is_empty() {
        return Ok(());
    }
    println!("{}", ui::section("Label logos"));
    println!(
        "  {}, one to two requests each",
        ui::plural(targets.len(), "label")
    );
    if super::fetch::asked_nothing(
        asked,
        &targets
            .iter()
            .map(|target| target.name.clone())
            .collect::<Vec<_>>(),
    ) {
        return Ok(());
    }

    let (mut written, mut none, mut failed) = (0usize, 0usize, 0usize);
    let mut pending = queue(&targets);
    let mut done = 0usize;
    let total = targets.len();
    while let Some((target, retried)) = pending.pop_front() {
        print!("\r  asking: {}/{}", done + 1, total);
        let _ = std::io::Write::flush(&mut std::io::stdout());
        match attempt_label(transport, backoff, target, key) {
            Ok(outcome) => {
                store_label(held, target, &outcome);
                sources::save(held, path)?;
                match outcome {
                    Outcome::Written { new: true, .. } => written += 1,
                    Outcome::Written { new: false, .. } | Outcome::Nothing => none += 1,
                }
                done += 1;
            }
            Err(why) if why.must_stop() => return Err(why.into()),
            Err(why) if defer(&mut pending, target, retried, &why) => continue,
            Err(why) => {
                failed += 1;
                done += 1;
                super::fetch::report_failed(&target.name, &why);
            }
        }
    }
    println!();
    println!(
        "{} {written} written, {none} with no logo found, {failed} failed",
        ui::green("→")
    );
    Ok(())
}

fn attempt_label(
    transport: &mut dyn Ask,
    backoff: &[std::time::Duration],
    target: &LabelTarget,
    key: &str,
) -> Result<Outcome, Refusal> {
    let doc = match ask_with_backoff(
        transport,
        &fanarttv::label_lookup_url(&target.mbid, key),
        backoff,
    ) {
        Ok(doc) => doc,
        Err(Refusal::Missing) => return Ok(Outcome::Nothing),
        Err(why) => return Err(why),
    };
    let Some(url) =
        fanarttv::checked_label_logo_url(&doc, &target.mbid).map_err(Refusal::Failed)?
    else {
        return Ok(Outcome::Nothing);
    };
    if coverart::exists_beside(&target.destination, Kind::Logo) {
        return Ok(Outcome::Written { url, new: false });
    }
    let bytes = ask_bytes(transport, &url, backoff)?;
    let new = match coverart::write_image(&target.destination, Kind::Logo, (0, 1), &bytes) {
        Ok(coverart::Written::New(_)) => true,
        Ok(coverart::Written::Already(_)) => false,
        Err(why) => return Err(Refusal::Failed(why)),
    };
    Ok(Outcome::Written { url, new })
}

fn store_label(held: &mut sources::Sources, target: &LabelTarget, outcome: &Outcome) {
    let logo = match outcome {
        Outcome::Written { url, .. } => Some(Picture { url: url.clone() }),
        Outcome::Nothing => None,
    };
    held.set(SourceRecord {
        key: target.entity.key.clone(),
        source: fanarttv::LABEL_LOGO_SOURCE.to_string(),
        source_id: Some(target.mbid.clone()),
        fetched_at: clock::now_seconds(),
        confidence: sources::Confidence::Identified,
        facts: Facts::Label(LabelFacts {
            logo,
            ..Default::default()
        }),
    });
}

fn label_targets(
    catalog: &Catalog,
    held: &sources::Sources,
    wanted: &[String],
    scope: &super::fetch::Scope,
    data_dir: &Path,
    again: bool,
) -> Vec<LabelTarget> {
    catalog
        .labels
        .iter()
        .filter_map(|label| {
            if !super::fetch::reaches(wanted, &[label.name.as_str()])
                || !scope.has_label(&label.key)
            {
                return None;
            }
            // Explicit Diagnostic imports share the artwork presented for
            // this label. A later bulk pass should not download it again.
            if aede_core::label_logo::origin(data_dir, &label.key).is_some() {
                return None;
            }
            let entity = EntityRef::of(catalog, EntityKind::Label, label.id)?;
            let mbid = aede_core::label_logo::Identity::resolve(catalog, held, label.id)?.mbid?;
            let destination = coverart::asset_destination(data_dir, EntityKind::Label, &mbid)?;
            let missing_known_logo = !coverart::exists_beside(&destination, Kind::Logo)
                && held
                    .get(&entity, fanarttv::LABEL_LOGO_SOURCE)
                    .is_some_and(|record| {
                        record.matches_source_id(&mbid)
                            && matches!(&record.facts, Facts::Label(facts) if facts.logo.is_some())
                    });
            if !again
                && (super::fetch::has_rejected_source(
                    held,
                    &entity,
                    fanarttv::LABEL_LOGO_SOURCE,
                    &mbid,
                ) || (!missing_known_logo
                    && super::fetch::has_source_answer(
                        held,
                        &entity,
                        fanarttv::LABEL_LOGO_SOURCE,
                        &mbid,
                    )))
            {
                return None;
            }
            Some(LabelTarget {
                entity,
                name: label.name.clone(),
                destination,
                mbid,
            })
        })
        .collect()
}

#[cfg(test)]
#[path = "logos_tests.rs"]
mod tests;
