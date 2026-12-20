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
use aede_core::{clock, fanarttv, json::Json, musicbrainz};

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

#[derive(Clone)]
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
    completed: Vec<SourceRecord>,
}

impl ExtraReport {
    fn complete(&mut self, entity: &EntityRef, source: &str, mbid: &str) {
        self.completed.push(SourceRecord {
            key: entity.key.clone(),
            source: source.into(),
            source_id: Some(mbid.into()),
            fetched_at: clock::now_seconds(),
            confidence: sources::Confidence::Identified,
            facts: if entity.kind == EntityKind::Artist {
                Facts::Artist(Default::default())
            } else {
                Facts::Release(ReleaseFacts::default())
            },
        });
    }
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

        let selected = pending_artist_options(
            held,
            &target.entity,
            &target.mbid,
            &target.destination,
            asked.again,
            asked.fanart,
        );
        let retry_albums;
        let albums = if retried && !asked.again {
            retry_albums = target
                .albums
                .iter()
                .cloned()
                .map(|mut album| {
                    album.cover_allowed = album.cover_allowed
                        && artwork_pending(
                            held,
                            &album.entity,
                            fanarttv::ALBUM_COVER_SOURCE,
                            &album.release_group,
                            false,
                        );
                    album.cdart_allowed = album.cdart_allowed
                        && artwork_pending(
                            held,
                            &album.entity,
                            fanarttv::CDART_SOURCE,
                            &album.release_group,
                            false,
                        );
                    album
                })
                .collect::<Vec<_>>();
            &retry_albums
        } else {
            &target.albums
        };
        // A later logo failure cannot erase files or errors from earlier families.
        let mut extras = ExtraReport::default();
        let result = attempt(
            transport,
            backoff,
            target,
            albums,
            key,
            selected,
            &mut extras,
        );
        let mut changed = !extras.completed.is_empty();
        for receipt in extras.completed {
            held.set(receipt);
        }
        if let Ok(Some(outcome)) = &result {
            store(held, target, outcome);
            changed = true;
        }
        if changed {
            sources::save(held, path)?;
        }
        extras_written += extras.written;
        for why in extras.failed {
            failed += 1;
            super::fetch::report_failed(&format!("{} (artwork)", target.name), &why);
        }
        match result {
            Ok(outcome) => {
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
/// Every selected artist image is read from the same metadata answer. Image
/// download failures travel back separately from [`Outcome`] so a failure on
/// one optional family never costs the logo this attempt can still write.
fn attempt(
    transport: &mut dyn Ask,
    backoff: &[std::time::Duration],
    target: &Target,
    albums: &[AlbumTarget],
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

    for (wanted, kind, source, url) in [
        (
            selected.banner,
            Kind::Banner,
            fanarttv::BANNER_SOURCE,
            fanarttv::banner_url as fn(&Json) -> Option<String>,
        ),
        (
            selected.background,
            Kind::Background,
            fanarttv::BACKGROUND_SOURCE,
            fanarttv::background_url,
        ),
        (
            selected.portrait,
            Kind::Artist,
            fanarttv::PORTRAIT_ARTWORK_SOURCE,
            fanarttv::portrait_url,
        ),
    ] {
        if wanted
            && fetch_image(
                transport,
                backoff,
                &target.destination,
                kind,
                (0, 1),
                doc.as_ref().and_then(url),
                extras,
            )?
        {
            extras.complete(&target.entity, source, &target.mbid);
        }
    }
    if selected.album_cover || selected.cdart {
        // A missing artist response also completes each of its pending album families.
        let empty = Json::obj();
        fetch_album_artwork(
            transport,
            backoff,
            albums,
            doc.as_ref().unwrap_or(&empty),
            selected,
            extras,
        )?;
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

fn fetch_image(
    transport: &mut dyn Ask,
    backoff: &[std::time::Duration],
    folder: &Path,
    kind: Kind,
    position: (usize, usize),
    url: Option<String>,
    report: &mut ExtraReport,
) -> Result<bool, Refusal> {
    let Some(url) = url else { return Ok(true) };
    if coverart::exists_image(folder, kind, position) {
        return Ok(true);
    }
    let result = ask_bytes(transport, &url, backoff).and_then(|bytes| {
        coverart::write_image(folder, kind, position, &bytes)
            .map(|written| matches!(written, coverart::Written::New(_)))
            .map_err(Refusal::Failed)
    });
    match result {
        Ok(written) => {
            report.written += usize::from(written);
            Ok(true)
        }
        Err(why) if why.must_stop() => Err(why),
        Err(why) => {
            report.failed.push(why.to_string());
            Ok(false)
        }
    }
}

fn fetch_album_artwork(
    transport: &mut dyn Ask,
    backoff: &[std::time::Duration],
    albums: &[AlbumTarget],
    response: &Json,
    selected: FanartOptions,
    report: &mut ExtraReport,
) -> Result<(), Refusal> {
    for album in albums {
        let wants_cover = selected.album_cover && album.cover_allowed;
        let wants_disc = selected.cdart && album.cdart_allowed;
        if !wants_cover && !wants_disc {
            continue;
        }
        let artwork = fanarttv::album_artwork(response, &album.release_group).unwrap_or_default();
        let folder = coverart::extras_in(&album.destination);
        if wants_cover {
            let complete = aede_core::scan::cover_in(&album.destination).is_some()
                || fetch_image(
                    transport,
                    backoff,
                    &folder,
                    Kind::Front,
                    (0, 1),
                    artwork.cover,
                    report,
                )?;
            if complete {
                report.complete(
                    &album.entity,
                    fanarttv::ALBUM_COVER_SOURCE,
                    &album.release_group,
                );
            }
        }
        if wants_disc {
            let last_disc = artwork.discs.last().map_or(1, |(disc, _)| *disc) as usize;
            let mut complete = true;
            for (disc, url) in artwork.discs {
                complete &= fetch_image(
                    transport,
                    backoff,
                    &folder,
                    Kind::Media,
                    (disc as usize - 1, last_disc),
                    Some(url),
                    report,
                )?;
            }
            if complete {
                report.complete(&album.entity, fanarttv::CDART_SOURCE, &album.release_group);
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
    let edition_sources =
        (selected.album_cover || selected.cdart).then(|| held.edition_sources(catalog));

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

        let selected = pending_artist_options(held, &entity, mbid, &destination, again, selected);
        let albums = releases_by_artist
            .get(&artist_row.id)
            .into_iter()
            .flat_map(|releases| releases.iter().copied())
            .filter(|_| edition_sources.is_some())
            .filter(|release| scope.has_release(release.id))
            .filter_map(|release| {
                let album_entity = EntityRef::of(catalog, EntityKind::Release, release.id)?;
                let release_group = release
                    .release_group_mbid
                    .as_deref()
                    .filter(|id| musicbrainz::valid_id(id))
                    .or_else(|| {
                        release
                            .release_group_id
                            .and_then(|id| catalog.release_group(id))
                            .map(|group| group.mbid.as_str())
                            .filter(|id| musicbrainz::valid_id(id))
                    })
                    .or_else(|| {
                        edition_sources
                            .as_ref()?
                            .get(release.id, sources::MUSICBRAINZ)
                            .filter(|record| held.is_trusted(catalog, record))
                            .and_then(SourceRecord::musicbrainz_release_identity)
                            .and_then(|identity| match identity {
                                MusicBrainzReleaseIdentity::ReleaseGroup(group)
                                    if musicbrainz::valid_id(group) =>
                                {
                                    Some(group)
                                }
                                _ => None,
                            })
                    })?;
                let pending = |source| {
                    family_allowed(held, &album_entity, source, release_group, again)
                        && artwork_pending(held, &album_entity, source, release_group, again)
                };
                Some(AlbumTarget {
                    cover_allowed: selected.album_cover && pending(fanarttv::ALBUM_COVER_SOURCE),
                    cdart_allowed: selected.cdart && pending(fanarttv::CDART_SOURCE),
                    entity: album_entity,
                    release_group: release_group.to_owned(),
                    destination: PathBuf::from(&release.folder),
                })
            })
            .collect::<Vec<_>>();

        let needs_artist_art =
            selected.logo || selected.portrait || selected.background || selected.banner;
        let needs_album_art = albums
            .iter()
            .any(|album| album.cover_allowed || album.cdart_allowed);
        if !needs_artist_art && !needs_album_art {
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

fn artwork_pending(
    held: &sources::Sources,
    entity: &EntityRef,
    source: &str,
    mbid: &str,
    again: bool,
) -> bool {
    again
        || (!super::fetch::has_source_answer(held, entity, source, mbid)
            && !super::fetch::has_source_answer(held, entity, fanarttv::ARTWORK_SOURCE, mbid))
}

fn pending_artist_options(
    held: &sources::Sources,
    entity: &EntityRef,
    mbid: &str,
    destination: &Path,
    again: bool,
    selected: FanartOptions,
) -> FanartOptions {
    let allowed = |source| family_allowed(held, entity, source, mbid, again);
    let pending = |source| allowed(source) && artwork_pending(held, entity, source, mbid, again);
    let missing_known_logo = !coverart::exists_beside(destination, Kind::Logo)
        && held
            .get(entity, fanarttv::LOGO_SOURCE)
            .is_some_and(|record| {
                record.matches_source_id(mbid)
                    && matches!(&record.facts, Facts::Artist(facts) if facts.logo.is_some())
            });
    FanartOptions {
        logo: selected.logo
            && allowed(fanarttv::LOGO_SOURCE)
            && (again
                || missing_known_logo
                || !super::fetch::has_source_answer(held, entity, fanarttv::LOGO_SOURCE, mbid)),
        banner: selected.banner
            && pending(fanarttv::BANNER_SOURCE)
            && (again || !coverart::exists_beside(destination, Kind::Banner)),
        background: selected.background && pending(fanarttv::BACKGROUND_SOURCE),
        portrait: selected.portrait
            && pending(fanarttv::PORTRAIT_ARTWORK_SOURCE)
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
