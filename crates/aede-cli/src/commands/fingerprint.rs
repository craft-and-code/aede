//! `aede fingerprint`: work out what each file's audio *is*.
//!
//! The local half of identifying by sound, and the counterpart of
//! `fetch --identify` the way `aede extract` is the counterpart of
//! `fetch --covers`: **this one computes and touches no network, that one asks
//! and computes nothing.** Two commands, each doing one thing, and the line
//! that gives up in either names the other.
//!
//! Kept apart for a reason beyond symmetry. Fingerprinting decodes the audio,
//! which is minutes of work over a large library; asking AcoustID is one small
//! request per file at three a second. Folded together, a network pass that
//! failed halfway would have to decode everything again to be retried.
//!
//! # Only the files that need it
//!
//! By default, the files whose tags cannot identify them — no title, or no
//! artist. Those are what this feature exists to rescue, and decoding a
//! library that is already correctly tagged is hours of work to confirm what
//! the tags say. A folder or a name given as an argument widens it; `--full`
//! takes everything, including files fingerprinted before.
//!
//! # Where it is kept, and why it is not in `sources.json`
//!
//! On the file entry in the catalog, beside the integrity verdict. Both are
//! Aède's own conclusions about the bytes — worked out, not fetched — and both
//! survive a rescan that leaves the file alone and are dropped by one that
//! finds it changed. `sources.json` is for what somebody *else* said, and
//! nobody said this.

use aede_core::model::{Catalog, Id};
use aede_core::{fingerprint, store};
use aede_server::FINGERPRINT_PROGRESS_PREFIX;

use super::Res;
use crate::args::Args;
use crate::ui;

/// A file to fingerprint, and why it is in the list.
struct Target {
    id: Id,
    path: String,
    seconds: u32,
}

/// What the command would do, and why it would leave the rest alone.
struct Survey {
    targets: Vec<Target>,
    /// Skipped: a fingerprint is already stored and `--full` was not given.
    done: usize,
    /// Skipped: the tags name this file, so nothing needs rescuing.
    named: usize,
    /// Skipped: the tags already carry the identifier a lookup would return.
    already_identified: usize,
    /// Skipped: the catalog knows no length, and a lookup needs one.
    no_length: usize,
}

pub fn fingerprint(args: &Args) -> Res {
    let full = args.has("full");
    let missing = args.has("missing");
    if full && missing {
        return Err("--full and --missing are mutually exclusive".into());
    }
    let mut catalog = super::load(args)?;
    let scope = super::scope_of(args, &catalog)?;
    let wanted = super::fetch::names_given(args);
    if args.has("list") {
        return listed(&catalog, &scope, &wanted);
    }
    let selection = if full {
        Selection::Full
    } else if missing {
        Selection::Missing
    } else {
        Selection::Unidentified
    };
    let survey = survey(&catalog, &scope, &wanted, selection);
    let total = survey.targets.len();
    let delegated = std::env::var("AEDE_FINGERPRINT_PROGRESS").as_deref() == Ok("1");

    println!("{}", ui::section("Fingerprint"));
    skipped(&survey);
    if delegated {
        println!("{FINGERPRINT_PROGRESS_PREFIX}0 {total} 0");
    }
    if survey.targets.is_empty() {
        println!("  {}", ui::dim("nothing to fingerprint"));
        return Ok(());
    }

    // A no-op run does not require a decoder.
    let Some(by) = fingerprint::find() else {
        return Err(fingerprint::missing().into());
    };

    println!(
        "  {} to decode, with {}",
        ui::plural(survey.targets.len(), "file"),
        by.program()
    );
    println!(
        "  {}",
        ui::dim(
            "decoding is the slow part; what comes out is stored in the catalog \
             and never computed twice"
        )
    );
    if args.has("dry-run") {
        for target in &survey.targets {
            println!("  {}", ui::dim(&ui::literal(&target.path)));
        }
        println!("  {}", ui::dim("nothing was decoded: --dry-run"));
        return Ok(());
    }

    let (mut done, mut failed) = (0usize, 0usize);
    // Bound progress records so large libraries leave room for the final
    // summary in the worker's diagnostic capture.
    let progress_step = total.div_ceil(1000);
    for (nth, target) in survey.targets.iter().enumerate() {
        if !delegated {
            print!("\r  decoding: {}/{}", nth + 1, total);
            let _ = std::io::Write::flush(&mut std::io::stdout());
        }
        match fingerprint::of(by, std::path::Path::new(&target.path), target.seconds) {
            Ok(print) => {
                done += 1;
                if let Some(file) = catalog.files.get_mut(target.id as usize) {
                    file.fingerprint = Some(print);
                }
            }
            Err(why) => {
                failed += 1;
                eprintln!(
                    "\r  {} {}: {}",
                    ui::red("×"),
                    ui::literal(&target.path),
                    ui::literal(&why)
                );
            }
        }
        let processed = nth + 1;
        if delegated && processed < total && processed.is_multiple_of(progress_step) {
            println!("{FINGERPRINT_PROGRESS_PREFIX}{processed} {total} {failed}");
        }
    }
    println!();

    // Written once at the end rather than per file: the catalog is one
    // document, and rewriting it a thousand times would cost more than the
    // decoding did.
    if done > 0 {
        store::save(&catalog, &store::catalog_path(&super::data_dir(args)))?;
    }
    if delegated {
        println!("{FINGERPRINT_PROGRESS_PREFIX}{total} {total} {failed}");
    }
    println!("{} {done} fingerprinted, {failed} failed", ui::green("→"));
    if done > 0 {
        println!(
            "  {}",
            ui::dim("aede fetch --identify asks AcoustID what they are")
        );
    }
    if delegated && failed > 0 {
        return Err(format!("{failed} files could not be fingerprinted").into());
    }
    Ok(())
}

/// `aede fingerprint --list`: what is stored, in full.
///
/// **A conclusion this program keeps and never shows is a dead end** — the same
/// fault `source_id` had, held from the layer's first version and displayed
/// nowhere. It bites harder here, because a fingerprint is the one value in the
/// catalog a reader can check from outside: `fpcalc` prints the same string for
/// the same file, and two copies of an album either agree or they do not.
/// Withholding it made that check impossible and made `doctor`'s "the same
/// audio" verdict something to be taken on trust.
///
/// Printed **whole**, one value to a line, and deliberately not in a table. The
/// point of the value is that it can be compared, and a fingerprint truncated
/// to a column width compares equal to nothing; on its own line it survives a
/// pipe, a `grep` and a `diff`. That is worth more here than a tidy screen.
fn listed(catalog: &Catalog, scope: &[String], wanted: &[String]) -> Res {
    println!("{}", ui::section("Fingerprint"));
    let (mut held, mut without) = (0usize, 0usize);
    for file in &catalog.files {
        if !super::in_scope(&file.path, scope) {
            continue;
        }
        let title = first(file, "title");
        let artist = first(file, "artist");
        if !super::fetch::reaches(wanted, &[title, artist, &file.path]) {
            continue;
        }
        let Some(print) = &file.fingerprint else {
            without += 1;
            continue;
        };
        held += 1;
        println!("  {}", ui::literal(&file.path));
        println!("  {}", ui::dim(&format!("{} s", print.seconds)));
        println!("  {}", ui::literal(&print.data));
        println!();
    }

    if held == 0 {
        println!(
            "  {}",
            ui::dim(match without {
                0 => "no file here",
                _ => "none of these has a fingerprint yet: aede fingerprint computes them",
            })
        );
        return Ok(());
    }
    println!(
        "{} {} held",
        ui::green("→"),
        ui::plural(held, "fingerprint")
    );
    if without > 0 {
        println!(
            "  {}",
            ui::dim(&format!(
                "{} without one: aede fingerprint computes them",
                ui::plural(without, "file")
            ))
        );
    }
    // The command to compare against, spelled exactly, **and the flag not to
    // add**. `-length 0` includes the whole input instead of fpcalc's default
    // 120-second preview. `fpcalc` numbers algorithms from one and ffmpeg from zero, so
    // `fpcalc -algorithm 1` is a different algorithm and answers a different
    // string — measured, not assumed. A reader told to compare, who reached for
    // the flag whose number they had just been shown, would conclude that Aède
    // was wrong. Naming the trap costs a line and saves that hour.
    println!(
        "  {}",
        ui::dim(
            "compare with: fpcalc -length 0 \"<file>\" — its default algorithm, not -algorithm 1, which is another one"
        )
    );
    println!(
        "  {}",
        ui::dim("aede doctor reports files whose fingerprints are identical")
    );
    Ok(())
}

/// Sorts every file into one of the four.
///
/// `full` widens twice over: it takes files that already have a fingerprint,
/// and files the tags already name. Those are two different reasons to skip,
/// and one flag lifting both is what somebody means by "do it all".
#[derive(Clone, Copy, PartialEq, Eq)]
enum Selection {
    Unidentified,
    Missing,
    Full,
}

fn survey(catalog: &Catalog, scope: &[String], wanted: &[String], selection: Selection) -> Survey {
    // Index the canonical tag-derived recording identities once, rather than
    // scanning every track again for each file or duplicating tag spellings.
    let identified: std::collections::HashSet<Id> = catalog
        .tracks
        .iter()
        .filter(|track| {
            track
                .mbid
                .as_deref()
                .is_some_and(|id| !id.trim().is_empty())
        })
        .map(|track| track.file_id)
        .collect();
    let mut out = Survey {
        targets: Vec::new(),
        done: 0,
        named: 0,
        already_identified: 0,
        no_length: 0,
    };
    for file in &catalog.files {
        if !super::in_scope(&file.path, scope) {
            continue;
        }
        // A name reaches a file by what its tags call it — which for the files
        // this command is about is often nothing, so a name given here mostly
        // means "this folder", and the scope is the better tool.
        let title = first(file, "title");
        let artist = first(file, "artist");
        if !super::fetch::reaches(wanted, &[title, artist, &file.path]) {
            continue;
        }
        if file.fingerprint.is_some() && selection != Selection::Full {
            out.done += 1;
            continue;
        }
        // The sharpest skip of the four, and the one worth naming: a file
        // tagged by Picard already carries `musicbrainz_recordingid`, which is
        // **exactly what a lookup would answer with**. Decoding it would spend
        // minutes and a request to be told something the file already says.
        //
        // The same lesson the Discogs note ends on: before reaching for a
        // service, check whether the identifier you want is already in hand.
        // `--full` lifts it, because a *wrong* recording identifier is the one
        // thing nothing else in this program can catch.
        if selection == Selection::Unidentified && identified.contains(&file.id) {
            out.already_identified += 1;
            continue;
        }
        // The point of the whole thing: a file whose tags identify it does not
        // need rescuing, and decoding it costs the same as decoding one that
        // does. ARTISTS is the explicit multi-value counterpart of ARTIST;
        // either can name the track without an acoustic lookup.
        if selection == Selection::Unidentified
            && !title.trim().is_empty()
            && (!artist.trim().is_empty()
                || file
                    .first_tag("artists")
                    .is_some_and(|name| !name.trim().is_empty()))
        {
            out.named += 1;
            continue;
        }
        // A lookup is a fingerprint *and* a length, and the length comes from
        // the file's own header at scan time. Without one there is nothing to
        // ask, so there is nothing to decode for.
        let Some(seconds) = length(file) else {
            out.no_length += 1;
            continue;
        };
        out.targets.push(Target {
            id: file.id,
            path: file.path.clone(),
            seconds,
        });
    }
    out
}

/// The file's length in whole seconds, when the catalog knows one.
fn length(file: &aede_core::model::AudioFile) -> Option<u32> {
    let ms = file.properties.duration_ms?;
    let seconds = u32::try_from(ms / 1000).ok()?;
    (seconds > 0).then_some(seconds)
}

/// The first value of a tag, or the empty string.
fn first<'a>(file: &'a aede_core::model::AudioFile, key: &str) -> &'a str {
    file.tags
        .get(key)
        .and_then(|values| values.first())
        .map(String::as_str)
        .unwrap_or_default()
}

/// Says what was left alone and why, whether or not there is work to do.
///
/// The question a reader has when nothing happens — *why is my file not in
/// there* — is the same one they have when something does, and this command
/// skips for three quite different reasons.
///
/// Both forms of every sentence are written out because [`ui::plural`] puts
/// the count *in* the sentence, and a count that opens a sentence takes the
/// verb with it.
fn skipped(survey: &Survey) {
    super::print_skipped_counts(
        &[
            (
                // Both ways out, on the line that raises the question. A reader
                // reading "12 files have one already" wants one of two things —
                // to compute them again, or to *see* them — and the first version
                // named only the destructive one. **A capability that becomes
                // possible at a particular moment is named at that moment**, not
                // only in `--help`: it is the line this reader is looking at.
                survey.done,
                "has one already: --list shows it, --full computes it again",
                "have one already: --list shows them, --full computes them again",
            ),
            (
                survey.already_identified,
                "already carries a MusicBrainz recording id — what a lookup would \
             answer: --full fingerprints it anyway",
                "already carry a MusicBrainz recording id — what a lookup would \
             answer: --full fingerprints them anyway",
            ),
            (
                survey.named,
                "is named by its own tags: --full fingerprints it anyway",
                "are named by their own tags: --full fingerprints them anyway",
            ),
            (
                survey.no_length,
                "has no length on record, and a lookup needs one: aede scan reads it",
                "have no length on record, and a lookup needs one: aede scan reads them",
            ),
        ],
        "file",
    );
}

#[cfg(test)]
#[path = "fingerprint_tests.rs"]
mod tests;
