//! `fetch --covers`: the front image, for albums that have none.
//!
//! # This command downloads. It does not extract.
//!
//! For one release it did both: a local extraction pass ran first, so that a
//! picture already inside the files was never downloaded. It was reverted —
//! see the note in `CLAUDE.md`. Two commands doing the same writing, one of
//! them without saying so in its name, was harder to hold in the head than the
//! duplicated request it saved. `aede extract` extracts, this downloads, and
//! the line that skips an album whose files carry the image names the other.
//!
//! # It never touches an album that already has artwork
//!
//! The catalog answers that offline and exactly: a file says whether the image
//! is inside it ([`aede_core::model::AudioFile::has_embedded_art`]) and a
//! release says whether one sits beside it
//! ([`aede_core::model::Release::cover_path`], which the scanner fills from
//! `cover.jpg`, `folder.jpg` and the rest). Either of them and the album is not
//! asked about at all — no request, no file, nothing.
//!
//! There is deliberately **no `--replace`**. Overwriting artwork somebody chose
//! is not a thing this command should be able to do by accident, and the one
//! way to change a cover stays what it always was: put the file there yourself.
//!
//! # Two requests, and the first one is small
//!
//! The archive answers a record with an *index* — a small JSON document naming
//! every image it holds and, for each, the thumbnail widths it has generated.
//! So the sizes are read out of the answer rather than guessed at, and a record
//! with no artwork costs one small request instead of a failed download.
//!
//! # What is written, and what is refused
//!
//! `cover.jpg` or `cover.png` beside the music, which the scanner looks for:
//! the file is registered nowhere, the next scan simply discovers it, exactly
//! as it would one put there by hand. JPEG and static PNG are decoded and their
//! complete containers validated before publication — see
//! [`aede_core::coverart::write_image`] for formats and resource limits.
//!
//! # `--images`: the back, the booklet, the disc
//!
//! The archive usually holds more than the front. With `--images` the rest is
//! downloaded too, into an `artwork/` subfolder — never beside the music, for
//! the reason set out on [`aede_core::coverart::EXTRAS`].
//!
//! It widens what is asked about, and the header says so: an album that has a
//! cover already is skipped by the ordinary pass and is not skipped by this
//! one, because the cover is not the question. A separate attributed completion
//! record is saved only after every extra image succeeded. An interrupted run
//! can then resume the missing images without replacing the ones already saved.

// Compiled in every build, for the reason `fetch` is.
#![cfg_attr(not(feature = "fetch"), allow(dead_code))]

use aede_core::coverart::{self, Size};
use aede_core::model::{Catalog, EntityKind};
use aede_core::sources::{self, Facts, MusicBrainzReleaseIdentity, ReleaseFacts, SourceRecord};
use aede_core::user::EntityRef;
use aede_core::{clock, musicbrainz};

use crate::ui;

use super::Res;
use super::fetch::{Ask, Refusal, ask_bytes, ask_with_backoff, defer, queue};

/// The width used when `--size` is not given.
///
/// Large enough to look right full-screen on a phone, small enough that a few
/// hundred of them are a few hundred megabytes rather than a few gigabytes.
/// A default rather than a required option because a value that is almost
/// always the same, demanded on every run, is a value nobody reads before
/// typing.
pub const DEFAULT_SIZE: Size = Size::Thumbnail(1200);

/// A completed Cover Art Archive extras pass, including a valid empty answer.
const ARTWORK_SOURCE: &str = coverart::ARTWORK_SOURCE;

/// An album to ask about, and where its image would go.
struct Target {
    entity: EntityRef,
    title: String,
    folder: String,
    /// Where to ask: the edition when the tags name one, the album otherwise.
    url: String,
    /// `true` when [`Target::url`] is already the image itself.
    ///
    /// The archive was asked about this album before and answered with an
    /// address, which was stored. If the picture is gone from the folder since
    /// — deleted, or a folder restored from a backup without it — that address
    /// is still the answer. Fetching it directly costs **one** request instead
    /// of two and asks the service nothing it has already been asked.
    known: bool,
    /// The current edition/group index when a trusted saved image address goes stale.
    index_after_miss: Option<String>,
    /// Whether the front image is wanted: `false` for an album that has a cover
    /// already and is only in the list because `--images` wants the rest.
    cover: bool,
    /// Extra images are independently requested and reviewed.
    extras: bool,
}

impl Target {
    fn index_url(&self) -> &str {
        self.index_after_miss.as_deref().unwrap_or(&self.url)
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
    let (wanted, size, images) = (asked.names, asked.size, asked.images);
    let survey = survey(
        catalog,
        held,
        wanted,
        asked.scope,
        images,
        asked.again,
        asked.size_requested,
    );
    let targets = &survey.targets;
    println!("{}", ui::section("Cover art"));
    if targets.is_empty() {
        super::fetch::print_nothing_to_ask(asked);
        skipped(&survey);
        return Ok(());
    }

    // Two requests for an album that has artwork, one for an album that has
    // none, so the estimate is a range rather than a number and says which.
    let least = targets.len() as u64 * musicbrainz::REQUEST_INTERVAL.as_millis() as u64;
    match images {
        // With `--images` an album that has a cover is still worth asking
        // about, so the list is most of the library rather than the gaps in
        // it. Saying "album" here would understate an hour as a minute.
        true => println!(
            "  {} to ask about, cover or no cover, {} to {}",
            ui::plural(targets.len(), "album"),
            ui::long_duration(least),
            ui::long_duration(least * 2)
        ),
        false => println!(
            "  {} without a cover, usually one or two requests each, {} to {}",
            ui::plural(targets.len(), "album"),
            ui::long_duration(least),
            ui::long_duration(least * 2)
        ),
    }
    println!(
        "  {}",
        ui::dim(&format!(
            "images are written as cover.jpg beside the music, at {}; \
             an album that already has one is never touched",
            size.as_str()
        ))
    );
    if images {
        println!(
            "  {}",
            ui::dim(&format!(
                "--images: the back, the booklet and the rest go into {}/ in each \
                 album's folder; completed downloads are reused, partial ones resume",
                coverart::EXTRAS
            ))
        );
    }
    skipped(&survey);
    if super::fetch::asked_nothing(
        asked,
        &targets.iter().map(|t| t.title.clone()).collect::<Vec<_>>(),
    ) {
        return Ok(());
    }

    let (mut written, mut none, mut failed) = (0usize, 0usize, 0usize);
    let mut extras = 0usize;
    let mut pending = queue(targets);
    let mut done = 0usize;
    let total = targets.len();
    while let Some((target, retried)) = pending.pop_front() {
        print!("\r  asking: {}/{}", done + 1, total);
        let _ = std::io::Write::flush(&mut std::io::stdout());

        // A working saved address needs no index. A missing or unreadable image
        // can be looked up again when we still know the edition or release group.
        let mut unavailable = Refusal::Missing;
        if target.known {
            match download(transport, backoff, &target.url, &target.folder) {
                Ok(new) => {
                    written += usize::from(new);
                    done += 1;
                    continue;
                }
                Err(FrontFailure::Unavailable(error)) if target.index_after_miss.is_some() => {
                    unavailable = error;
                }
                Err(failure) => {
                    let why = failure.into_refusal();
                    if why.must_stop() {
                        return Err(why.into());
                    }
                    if defer(&mut pending, target, retried, &why) {
                        continue;
                    }
                    failed += 1;
                    done += 1;
                    super::fetch::report_failed(&target.title, &why);
                    continue;
                }
            }
        }

        let index = match ask_with_backoff(transport, target.index_url(), backoff) {
            Ok(index) => index,
            Err(why) if why.must_stop() => return Err(why.into()),
            Err(why) if defer(&mut pending, target, retried, &why) => {
                continue;
            }
            // The archive answers `404` for a record it holds no image of, so
            // a failure here is nearly always that: a real answer, recorded so
            // the next run does not ask again.
            //
            // It used to be read out of the message text — `detail.contains
            // ("404")` — which is a comparison that stops working the day the
            // wording changes, and says nothing when it does. The transport
            // knows the status; it now hands back what it knew.
            Err(why) => {
                match why {
                    Refusal::Missing => {
                        none += 1;
                        if target.cover {
                            store(held, target, None);
                        }
                        if target.extras {
                            store_artwork(held, target);
                        }
                        sources::save(held, path)?;
                    }
                    other => {
                        failed += 1;
                        super::fetch::report_failed(&target.title, &other);
                    }
                }
                done += 1;
                continue;
            }
        };

        if let Err(why) = coverart::validate_index(&index) {
            failed += 1;
            done += 1;
            super::fetch::report_failed(&target.title, &why);
            continue;
        }

        // The other images first, while the index is in hand: an album whose
        // front download fails still has a booklet worth keeping, and asking
        // the archive twice for the same document to avoid that would be rude.
        if target.extras {
            let folder = coverart::extras_in(std::path::Path::new(&target.folder));
            let missing = missing_extras(&index, size, &folder);
            // Reopen a completed pass before repairing lost files so any
            // interruption leaves an ordinary retry possible.
            if !missing.is_empty()
                && let Some(previous) = held.records.iter().position(|record| {
                    record.source == ARTWORK_SOURCE
                        && record.entity() == target.entity
                        && record.matches_source_id(target.index_url())
                })
            {
                held.records.remove(previous);
                sources::save(held, path)?;
            }
            match download_others(transport, backoff, &missing, &folder, &mut extras) {
                Ok(()) => {
                    store_artwork(held, target);
                    sources::save(held, path)?;
                }
                Err(why) if why.must_stop() => return Err(why.into()),
                Err(why) => {
                    failed += 1;
                    super::fetch::report_failed(&target.title, &why);
                }
            }
        }

        if !target.cover {
            done += 1;
            continue;
        }

        let fronts = coverart::front_variants(&index, size);
        let Some(front) = fronts.first() else {
            none += 1;
            store(held, target, None);
            sources::save(held, path)?;
            done += 1;
            continue;
        };

        // Once the index replaces a missing address, keep its new address even
        // if the transfer fails so the next run can retry the new image directly.
        if (target.known && target.url != front.url)
            || held.get(&target.entity, coverart::SOURCE).is_some_and(
                |record| matches!(&record.facts, Facts::Release(facts) if facts.cover_art.is_none()),
            )
        {
            store(held, target, Some(front.url.clone()));
            sources::save(held, path)?;
        }

        let result = fronts
            .into_iter()
            .filter(|front| !target.known || front.url != target.url)
            .find_map(
                |front| match download(transport, backoff, &front.url, &target.folder) {
                    Err(FrontFailure::Unavailable(error)) => {
                        if error != Refusal::Missing {
                            unavailable = error;
                        }
                        None
                    }
                    Err(FrontFailure::Other(error)) => Some(Err(error)),
                    Ok(new) => Some(Ok((new, front.url))),
                },
            )
            .unwrap_or(Err(unavailable));

        match result {
            Ok((new, url)) => {
                written += usize::from(new);
                store(held, target, Some(url));
                sources::save(held, path)?;
            }
            Err(why) if why.must_stop() => return Err(why.into()),
            Err(why) if defer(&mut pending, target, retried, &why) => continue,
            Err(why) => {
                failed += 1;
                super::fetch::report_failed(&target.title, &why);
            }
        }
        done += 1;
    }
    println!();

    match images {
        true => println!(
            "{} {written} covers, {extras} other images, \
             {none} with no cover in the archive, {failed} failed",
            ui::green("→")
        ),
        false => println!(
            "{} {written} written, {none} with no cover in the archive, {failed} failed",
            ui::green("→")
        ),
    }
    if written > 0 {
        // The file is not in the catalog until something reads the disk again,
        // and a reader who is not told that will conclude the write failed.
        println!(
            "  {}",
            ui::dim("aede scan picks them up — nothing registers a file, the scan finds it")
        );
    }
    Ok(())
}

/// Downloads a missing front; `false` means the disk already has one.
enum FrontFailure {
    Unavailable(Refusal),
    Other(Refusal),
}

impl FrontFailure {
    fn into_refusal(self) -> Refusal {
        match self {
            Self::Unavailable(error) | Self::Other(error) => error,
        }
    }
}

fn download(
    transport: &mut dyn Ask,
    backoff: &[std::time::Duration],
    url: &str,
    folder: &str,
) -> Result<bool, FrontFailure> {
    // A completed download may be newer than the catalog used by this pass.
    // Share the writer's cover lookup so every accepted filename is reused.
    let folder = std::path::Path::new(folder);
    if aede_core::scan::cover_in(folder).is_some() {
        return Ok(false);
    }
    let bytes = match ask_bytes(transport, url, backoff) {
        Err(why) if !why.must_stop() && aede_core::scan::cover_in(folder).is_some() => {
            return Ok(false);
        }
        Err(why @ (Refusal::Missing | Refusal::UnavailableImage(_))) => {
            return Err(FrontFailure::Unavailable(why));
        }
        Err(error) => return Err(FrontFailure::Other(error)),
        Ok(bytes) => bytes,
    };
    // Both guards — a recognised image header, and nothing overwritten — live
    // in one place, shared with `aede artwork`. Written twice they would
    // eventually differ, and the difference would only show as a corrupt file
    // in somebody's library.
    match coverart::write_beside_checked(folder, &bytes) {
        Ok(_) => Ok(true),
        Err(_) if aede_core::scan::cover_in(folder).is_some() => Ok(false),
        Err(coverart::ImageWriteError::InvalidImage(error)) => {
            Err(FrontFailure::Unavailable(Refusal::Failed(error)))
        }
        Err(coverart::ImageWriteError::Publication(error)) => {
            Err(FrontFailure::Other(Refusal::Failed(error)))
        }
    }
}

struct Extra {
    kind: coverart::Kind,
    position: (usize, usize),
    variants: Vec<coverart::Front>,
}

fn missing_extras(
    index: &aede_core::json::Json,
    size: Size,
    folder: &std::path::Path,
) -> Vec<Extra> {
    let rest: Vec<_> = coverart::images_with_variants(index, size)
        .into_iter()
        .filter(|(kind, _)| *kind != coverart::Kind::Front)
        .collect();
    let kinds: Vec<_> = rest.iter().map(|(kind, _)| *kind).collect();
    rest.into_iter()
        .zip(coverart::positions(&kinds))
        .filter_map(|((kind, variants), position)| {
            (!coverart::exists_image(folder, kind, position)).then_some(Extra {
                kind,
                position,
                variants,
            })
        })
        .collect()
}

/// Count each publication immediately so a later failure cannot hide it.
fn download_others(
    transport: &mut dyn Ask,
    backoff: &[std::time::Duration],
    missing: &[Extra],
    folder: &std::path::Path,
    written: &mut usize,
) -> Result<(), Refusal> {
    let mut failure = None;
    for image in missing {
        if coverart::exists_image(folder, image.kind, image.position) {
            continue;
        }
        let mut unavailable = Refusal::Missing;
        let output = image
            .variants
            .iter()
            .find_map(|variant| {
                let bytes = match ask_bytes(transport, &variant.url, backoff) {
                    Ok(bytes) => bytes,
                    Err(Refusal::Missing) => return None,
                    Err(error @ Refusal::UnavailableImage(_)) => {
                        unavailable = error;
                        return None;
                    }
                    Err(error) => return Some(Err(error)),
                };
                match coverart::write_image_checked(folder, image.kind, image.position, &bytes) {
                    Ok(written) => Some(Ok(written)),
                    Err(coverart::ImageWriteError::Publication(error)) => {
                        Some(Err(Refusal::Failed(error)))
                    }
                    Err(coverart::ImageWriteError::InvalidImage(error)) => {
                        unavailable = Refusal::Failed(error);
                        None
                    }
                }
            })
            .unwrap_or(Err(unavailable));
        match output {
            Ok(coverart::Written::New(_)) => *written += 1,
            Ok(coverart::Written::Already(_)) => {}
            Err(error) if error.must_stop() => return Err(error),
            Err(error) => {
                failure.get_or_insert(error);
            }
        }
    }
    failure.map_or(Ok(()), Err)
}

/// Files what the archive answered, including when the answer was nothing.
fn store(held: &mut sources::Sources, target: &Target, cover: Option<String>) {
    held.set(SourceRecord {
        key: target.entity.key.clone(),
        source: coverart::SOURCE.to_string(),
        // The namespaced index identifies the question, even for an empty
        // answer. An edition and a release group can use the same UUID.
        source_id: Some(target.index_url().to_owned()),
        fetched_at: clock::now_seconds(),
        // Asked by identifier, through a link the catalog or MusicBrainz
        // supplied: nothing here was matched by name.
        confidence: sources::Confidence::Identified,
        facts: Facts::Release(ReleaseFacts {
            cover_art: cover,
            ..Default::default()
        }),
    });
}

fn store_artwork(held: &mut sources::Sources, target: &Target) {
    held.set(SourceRecord {
        key: target.entity.key.clone(),
        source: ARTWORK_SOURCE.to_string(),
        source_id: Some(target.index_url().to_owned()),
        fetched_at: clock::now_seconds(),
        confidence: sources::Confidence::Identified,
        facts: Facts::Release(ReleaseFacts::default()),
    });
}

/// What the pass would do, and why it would leave the rest alone.
///
/// The counts are not decoration. The first version printed one sentence for
/// four quite different states — "every album already has a cover, or none has
/// been identified yet" — and a reader who deleted a cover to see what would
/// happen had no way to learn that the image was inside the files all along.
/// **A filter the reader cannot see is a trap**, and this one was four filters
/// wearing a single word.
struct Survey {
    /// Albums with no artwork anywhere, that something has identified.
    targets: Vec<Target>,
    /// Skipped: the image is inside the files.
    embedded: usize,
    /// Skipped: an image sits in the folder already.
    beside: usize,
    /// Skipped: no cover, but nothing names this album to the archive.
    unidentified: usize,
    /// Skipped: the archive was already asked, and answered.
    asked: usize,
    /// Skipped: the applicable source answer was explicitly rejected.
    rejected: usize,
}

/// Looks at every album and sorts it into one of the five.
///
/// `images` changes what counts as finished. Without it the question is "has
/// this album a cover", and an album that has one is done. With it there is a
/// second question — "has this album's other artwork been fetched" — whose
/// answer is a completed extras record.
/// The directory alone cannot distinguish an interrupted transfer from a
/// finished one. `again` rechecks both negative answers and completed extras.
fn survey(
    catalog: &Catalog,
    held: &sources::Sources,
    wanted: &[String],
    scope: &super::fetch::Scope,
    images: bool,
    again: bool,
    size_requested: bool,
) -> Survey {
    let mut out = Survey {
        targets: Vec::new(),
        embedded: 0,
        beside: 0,
        unidentified: 0,
        asked: 0,
        rejected: 0,
    };
    let answers = held.edition_sources(catalog);
    for release in &catalog.releases {
        // Out of the folders asked about: not counted into any of the five
        // either, for the reason the lyrics pass gives — the counts explain
        // what this run could have asked about, and a record on another shelf
        // was never a candidate.
        if !scope.has_release(release.id) {
            continue;
        }
        // A name reaches an album by its title **or** by its artist, the same
        // rule the ordinary fetch uses: `--covers manson` should find the
        // records as well as the person.
        let by = release
            .album_artist_id
            .and_then(|id| catalog.artist(id))
            .map(|a| a.name.as_str())
            .unwrap_or_default();
        if !super::fetch::reaches(wanted, &[release.title.as_str(), by]) {
            continue;
        }
        // Embedded first, because it is the answer that surprises people: an
        // album can have no `cover.jpg` at all and still not want one.
        let embedded = has_embedded_art(catalog, release);
        // Only established absence releases a sidecar remembered by the scan.
        let cover_missing = !embedded
            && release.cover_path.as_deref().is_none_or(|path| {
                matches!(
                    std::fs::symlink_metadata(path),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound
                )
            });
        let Some(entity) = EntityRef::of(catalog, EntityKind::Release, release.id) else {
            out.unidentified += 1;
            continue;
        };
        // Prefer the local edition over a group or trusted source fallback.
        // Resolve this before reusing a receipt: the entity's folder key does
        // not change when its MusicBrainz identity is corrected.
        let lookup = release
            .mbid
            .as_deref()
            .filter(|id| musicbrainz::valid_id(id))
            .map(MusicBrainzReleaseIdentity::Edition)
            .or_else(|| {
                release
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
                    .map(MusicBrainzReleaseIdentity::ReleaseGroup)
            })
            .or_else(|| {
                answers
                    .get(release.id, sources::MUSICBRAINZ)
                    .filter(|record| held.is_trusted(catalog, record))
                    .and_then(SourceRecord::musicbrainz_release_identity)
                    .filter(|identity| match identity {
                        MusicBrainzReleaseIdentity::Edition(id)
                        | MusicBrainzReleaseIdentity::ReleaseGroup(id) => musicbrainz::valid_id(id),
                    })
            })
            .map(|identity| match identity {
                MusicBrainzReleaseIdentity::Edition(edition) => {
                    coverart::release_index_url(edition)
                }
                MusicBrainzReleaseIdentity::ReleaseGroup(group) => coverart::index_url(group),
            });
        let same_lookup = |record: &SourceRecord| {
            // A legacy answer without its lookup identity must be confirmed
            // once when a current selector exists. With no selector, a trusted
            // stored front remains recoverable as before.
            lookup
                .as_deref()
                .is_none_or(|url| record.matches_source_id(url))
        };
        let allowed = |source| {
            again
                || lookup.as_deref().is_none_or(|url| {
                    !super::fetch::has_rejected_source(held, &entity, source, url)
                })
        };
        let cover = cover_missing && allowed(coverart::SOURCE);
        let reindex = again || size_requested;
        let extras_allowed = images && allowed(ARTWORK_SOURCE);
        let extras = extras_allowed
            && (reindex || !held.get(&entity, ARTWORK_SOURCE).is_some_and(same_lookup));
        if !cover && !extras {
            if (cover_missing && !allowed(coverart::SOURCE)) || (images && !allowed(ARTWORK_SOURCE))
            {
                out.rejected += 1;
            } else {
                match embedded {
                    true => out.embedded += 1,
                    false => out.beside += 1,
                }
            }
            continue;
        }
        // Asked before — but *what* the answer was decides what happens now.
        //
        // "Asked, and the archive holds nothing" is a finished question, and
        // skipping it is what stops a second run costing an hour again. That
        // applies to the front only. Extra images have their own completion
        // record: a missing front says nothing about a booklet or a back.
        //
        // "Asked, and here is the image" is not finished when the image is no
        // longer in the folder. The address is still good, so the picture is
        // fetched again straight from it — one request, and the reader does not
        // have to discover `sources --forget` to get back a file they deleted.
        // With `--images` that shortcut is no use: the stored address is the
        // front and says nothing about the rest, so the index is asked for.
        if !reindex
            && let Some(record) = held
                .get(&entity, coverart::SOURCE)
                .filter(|record| held.is_trusted(catalog, record) && same_lookup(record))
        {
            let stored = match &record.facts {
                Facts::Release(ReleaseFacts { cover_art, .. }) => cover_art.clone(),
                _ => None,
            };
            match (stored, extras) {
                (Some(url), false) => {
                    out.targets.push(Target {
                        entity,
                        title: release.title.clone(),
                        folder: release.folder.clone(),
                        url,
                        known: true,
                        index_after_miss: lookup,
                        cover: true,
                        extras: false,
                    });
                    continue;
                }
                (None, false) => {
                    out.asked += 1;
                    continue;
                }
                (_, true) => {}
            }
        }
        let Some(url) = lookup else {
            out.unidentified += 1;
            continue;
        };
        out.targets.push(Target {
            entity,
            title: release.title.clone(),
            folder: release.folder.clone(),
            url,
            known: false,
            index_after_miss: None,
            cover,
            extras: extras_allowed,
        });
    }
    out
}

/// The albums this pass would ask about.
fn targets(catalog: &Catalog, held: &sources::Sources) -> Vec<Target> {
    survey(
        catalog,
        held,
        &[],
        &super::fetch::EVERYTHING,
        false,
        false,
        false,
    )
    .targets
}

/// What was left alone and why, one line per reason that applies.
///
/// Returned rather than printed so that the wording is testable: the line that
/// matters most here is the one naming `aede extract`, and it was missing for a
/// release — a reader who deletes a cover reaches for this command, is told the
/// image is inside the files, and has been handed a fact with no way forward.
/// **A command named only where nobody is looking is a command nobody has.**
///
/// Both forms of every sentence are written out because [`ui::plural`] puts the
/// count *in* the sentence, and a count that opens a sentence takes the verb
/// with it.
fn reasons(survey: &Survey) -> Vec<String> {
    let mut lines = Vec::new();
    for (count, one, many) in [
        (
            survey.embedded,
            "carries the image inside its files: aede extract writes it out beside them",
            "carry the image inside their files: aede extract writes it out beside them",
        ),
        (
            survey.beside,
            "already has an image in its folder",
            "already have an image in their folders",
        ),
        (
            survey.unidentified,
            "has no cover and nothing identifying it: aede fetch names it first",
            "have no cover and nothing identifying them: aede fetch names them first",
        ),
        // Only "asked, and the archive had nothing" reaches this line now: an
        // answer that named an image is re-fetched from the address it gave
        // rather than skipped, so nobody has to find `--forget` to get back a
        // file they deleted.
        (
            survey.asked,
            "was asked about already and the archive had no front image for it",
            "were asked about already and the archive had no front image for them",
        ),
        (
            survey.rejected,
            "has a rejected artwork answer: --full asks again",
            "have rejected artwork answers: --full asks again",
        ),
    ] {
        if count > 0 {
            let rest = match count {
                1 => one,
                _ => many,
            };
            lines.push(format!("{} {rest}", ui::plural(count, "album")));
        }
    }
    lines
}

/// Prints what [`reasons`] worked out, whether or not there is anything to do:
/// the question a reader has when nothing happens — *why is my album not in
/// there* — is the same one they have when something does.
fn skipped(survey: &Survey) {
    for line in reasons(survey) {
        println!("  {}", ui::dim(&line));
    }
}

/// `true` when any file of the release carries its own image.
fn has_embedded_art(catalog: &Catalog, release: &aede_core::model::Release) -> bool {
    release
        .track_ids
        .iter()
        .filter_map(|&id| catalog.track(id))
        .filter_map(|track| catalog.file(track.file_id))
        .any(|file| file.has_embedded_art)
}

/// How many albums a `--covers` pass would ask about, if it ran now.
pub fn waiting(catalog: &Catalog, held: &sources::Sources) -> usize {
    targets(catalog, held).len()
}

#[cfg(test)]
#[path = "covers_tests.rs"]
mod tests;
