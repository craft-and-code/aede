//! The `copy` command: put a selection somewhere that is not the library.
//!
//! A player, a card, an external drive. The destination is not a catalog and
//! will never be scanned, which is what separates this from everything else the
//! program does: it writes derived audio and companion files **outside** the
//! watched library. Nothing it does touches the catalog or what the
//! user wrote.
//!
//! The selection is the grammar's, not a set of filters of its own — the same
//! rule the listings follow. `aede copy /Volumes/USB --query "loved
//! rating:>=4"` reuses, exactly, what `aede query` would have shown.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use aede_core::copy::transcode::{self, Quality, Target};
use aede_core::copy::{self, Extras, Item, ItemKind, Plan, Recipe};
use aede_core::model::Catalog;
use aede_core::text;

use super::{Res, data_dir, export::ReservedOutputPaths, load, user_data};
use crate::args::Args;
use crate::ui::{self, Align, Table};

/// Files copied between two redraws of the progress line.
const REDRAW_EVERY: usize = 4;

pub fn copy(args: &Args) -> Res {
    let destination = destination(args)?;
    let catalog = load(args)?;

    // Copying a library into itself is not a mistake to notice afterwards: the
    // next scan reads the copies as new files, the catalog doubles, and
    // `doctor` reports every album as a duplicate of itself.
    if let Some(root) = copy::inside_a_watched_root(&catalog, &destination) {
        return Err(format!(
            "\"{}\" is inside the watched folder \"{root}\".\n\
             A copy is not a library: the next scan would read it back in and \
             every album would become its own duplicate.\n\
             Choose a destination outside your watched folders.",
            destination.display()
        )
        .into());
    }

    let extras = match args.value("extras") {
        None => Extras::default(),
        Some(word) => Extras::parse(word)
            .ok_or_else(|| format!("--extras takes {}: got \"{word}\"", Extras::NAMES))?,
    };
    let tracks = selection(args, &catalog)?;
    if tracks.is_empty() {
        return Err("nothing to copy: that selection matches no track".into());
    }

    // Asked of the volume rather than inferred from a filesystem name, and
    // overridable in both directions because a probe can only answer for the
    // folder it was run in.
    let target = convert(args)?;
    let chosen_quality = quality(args, target)?;
    // Invalid options remain errors in a no-write preview, before probing.
    args.number_or("threads", 0)?;
    let restrict = match (args.has("safe-names"), args.has("raw-names")) {
        (true, true) => return Err("--safe-names and --raw-names ask for opposite things".into()),
        (true, false) => true,
        (false, true) => false,
        (false, false) => args.has("dry-run") || copy::names::restricts_names(&destination),
    };

    let dsd_pcm_rate = args.dsd_pcm_rate()?;
    if args.has("dsd-pcm-rate")
        && !matches!(
            target,
            Some(transcode::Target::Flac | transcode::Target::Wav)
        )
    {
        return Err("--dsd-pcm-rate requires --compress flac or wav".into());
    }
    let recipe = Recipe {
        dsd_pcm_rate,
        extras,
        restrict_names: restrict,
        convert: target,
        quality: chosen_quality,
    };

    let protected = ReservedOutputPaths::new(&data_dir(args))?;
    let mut plan = copy::plan_with_companion_filter(&catalog, &tracks, &recipe, |path| {
        protected.conflict(path).map(|conflict| conflict.is_some())
    });
    if let Some(failure) = plan.rejected.first() {
        let source = failure
            .source
            .to_str()
            .map_or_else(|| format!("{:?}", failure.source), str::to_owned);
        return Err(format!("{source}: {}", failure.reason).into());
    }
    if !plan.items.iter().any(|item| item.kind == ItemKind::Audio) {
        return Err(
            "nothing to copy: no selected audio has a path relative to a watched folder".into(),
        );
    }
    for item in &plan.items {
        copy::validate_source(&item.source)?;
    }
    let omitted = if args.has("playlists") {
        plan.prepare_playlists(&catalog, &tracks)?
    } else {
        plan.remap_playlists()?
    };
    let overlaps_protected = protected.overlaps(&destination);
    for item in &plan.items {
        copy::validate_destination(&destination, &item.relative)?;
        if overlaps_protected {
            protected.check(&destination.join(&item.relative), "a copy")?;
        }
    }
    announce(&plan, &destination, restrict, &recipe);
    if omitted > 0 {
        println!(
            "  {}",
            ui::dim(&format!(
                "{omitted} playlist entries outside the selected audio were omitted"
            ))
        );
    }
    if args.has("dry-run") && !args.has("safe-names") && !args.has("raw-names") {
        println!(
            "  {}",
            ui::dim(
                "names are planned conservatively without probing; --raw-names previews original characters"
            )
        );
    }
    if args.has("dry-run") {
        println!(
            "  {}",
            ui::dim("--dry-run: nothing was written. Drop it to copy.")
        );
        return Ok(());
    }
    // Looked for once, before the first file rather than on each of nine
    // hundred — and before the first byte is written, so a missing encoder is
    // an error at the start rather than half a copy.
    let needs_encoder =
        plan.items
            .iter()
            .try_fold(false, |needed, item| -> Result<bool, String> {
                let pending = item.convert.is_some()
                    && (args.has("replace")
                        || args.has("verify-existing")
                        || !destination
                            .join(&item.relative)
                            .try_exists()
                            .map_err(|error| format!("{}: {error}", item.relative.display()))?);
                Ok(needed || (pending && !native_wave(item)?))
            })?;
    let ffmpeg = match needs_encoder {
        false => None,
        true => Some(transcode::find_ffmpeg().ok_or_else(transcode::missing_ffmpeg)?),
    };
    let threads = workers(args, &recipe, plan.items.len())?;
    room_for(&plan, &destination, args, threads)?;
    copy::validate_filesystem_names(&destination, &plan)?;
    if !args.has("replace")
        && plan
            .items
            .iter()
            .any(|item| !destination.join(&item.relative).exists())
    {
        copy::validate_new_publication(&destination)?;
    }
    run(
        &plan,
        &destination,
        args,
        &recipe,
        ffmpeg.as_deref(),
        threads,
    )
}

/// The format to encode into, when one was asked for.
fn convert(args: &Args) -> Result<Option<Target>, Box<dyn std::error::Error>> {
    let Some(word) = args.value("compress") else {
        return Ok(None);
    };
    Target::parse(word)
        .map(Some)
        .ok_or_else(|| format!("--compress takes {}: got \"{word}\"", Target::names()).into())
}

/// How hard the encoder should try, when it was said.
///
/// Refused rather than ignored in the two cases where it cannot be honoured,
/// and the second is the interesting one. `--compress wav --quality 128k` reads
/// as a request for small files; WAV has no quality setting at all, so the
/// option went into the void and the run produced files roughly eleven times
/// larger than the number that had just been typed. On the card this command
/// exists to fill, that is the difference between fitting and not.
///
/// Stopping costs nothing here — the check happens before a single file is
/// read — which is what settles it against a warning: a warning scrolls past a
/// plan and a progress line, and the run that follows is the wrong one.
fn quality(
    args: &Args,
    target: Option<Target>,
) -> Result<Option<Quality>, Box<dyn std::error::Error>> {
    let Some(word) = args.value("quality") else {
        return Ok(None);
    };
    let Some(target) = target else {
        return Err(
            "--quality says how to encode, and nothing is being encoded: add --compress".into(),
        );
    };
    if target.lossless() {
        return Err(format!(
            "--quality means nothing for {}: a lossless format keeps every sample, \
             so there is no quality to choose.\n\
             It applies to {}.\n\
             Drop --quality, or compress to one of those.",
            args.value("compress").unwrap_or("that format"),
            Target::lossy_names()
        )
        .into());
    }
    Quality::parse_for(target, word).map(Some).ok_or_else(|| {
        format!(
            "--quality for .{} takes {}: got \"{word}\"",
            target.extension(),
            target.quality_forms()
        )
        .into()
    })
}

/// Where the copy is going, checked before anything else is read.
///
/// **The folder must already exist.** Creating it would be friendlier exactly
/// once and catastrophic the rest of the time: `aede copy /Volumes/Player` with
/// the player unplugged would create `/Volumes/Player` on the internal disk and
/// quietly fill it with sixty gigabytes, leaving the user with a full disk, no
/// copy, and nothing on screen that said so.
///
/// **And it comes back canonical**, because the guard downstream compares it
/// against the watched roots — which `scan` stores canonical — as strings. A
/// destination reached through a symbolic link names the same folder by a
/// string that never compares equal, and "is this inside my library" answered
/// `no` for a folder that plainly was. On macOS that is the ordinary case
/// rather than a corner one: `/var` is a link to `/private/var`, so every path
/// under it exists in two spellings and only one of them is the catalog's.
/// `scan` and `check` both canonicalize what they are given; this is the same
/// step, in the one command that writes.
fn destination(args: &Args) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let Some(raw) = args.positionals.first() else {
        return Err("where to? aede copy /Volumes/Player --query \"loved\"".into());
    };
    if args.positionals.len() > 1 {
        return Err(format!(
            "one destination at a time: \"{}\" was not understood.\n\
             The selection goes in --query, not in the arguments.",
            args.positionals[1..].join(" ")
        )
        .into());
    }
    let path = PathBuf::from(raw);
    if !path.exists() {
        return Err(format!(
            "\"{raw}\" does not exist.\n\
             The folder is not created for you: a destination that is missing is \
             usually a drive that is not plugged in, and filling the internal disk \
             instead is the one outcome nobody wants."
        )
        .into());
    }
    if !path.is_dir() {
        return Err(format!("\"{raw}\" is not a folder").into());
    }
    Ok(path.canonicalize()?)
}

/// The tracks to copy: an expression, a saved collection, or the whole library.
fn selection(
    args: &Args,
    catalog: &Catalog,
) -> Result<Vec<aede_core::model::Id>, Box<dyn std::error::Error>> {
    let data = user_data(args, catalog)?;
    let held = super::sources_held(args)?;
    let context = aede_core::query::Context::new(catalog, &data, aede_core::user::LOCAL_USER)
        .with_sources(&held);
    let expression = match (args.value("query"), args.value("collection")) {
        (Some(_), Some(_)) => {
            return Err("--query and --collection both name a selection: give one".into());
        }
        (Some(expression), None) => expression.to_string(),
        (None, Some(name)) => data
            .collection(aede_core::user::LOCAL_USER, name)
            .map(|c| c.expression.clone())
            .ok_or_else(|| format!("no collection is called \"{name}\""))?,
        // No selection is the whole library, which is what somebody filling an
        // empty drive means. It is not a mistake, so it is not an error.
        (None, None) => String::new(),
    };
    aede_core::collections::require_catalogue_only(&expression)?;
    let parsed = aede_core::query::parse(&expression)?;
    if let Some((what, value)) = aede_core::query::unknown_values(&parsed, &context).first() {
        return Err(
            format!("no {what} matches \"{value}\".\nRun \"aede {what}s\" for the list.").into(),
        );
    }
    let mut tracks = aede_core::query::run(&parsed, &context);
    aede_core::user::AlbumSelection::new(&data, aede_core::user::LOCAL_USER)
        .retain_tracks(catalog, &mut tracks);
    Ok(tracks)
}

/// What the copy is about to do, said before it does it.
fn announce(plan: &Plan, destination: &Path, restrict: bool, recipe: &Recipe) {
    println!("{}", ui::section("Copy"));
    let counts = plan.counts();
    let mut table = Table::plain(2).align(1, Align::Right);
    for (kind, label) in [
        (ItemKind::Audio, "Tracks"),
        (ItemKind::Cover, "Covers"),
        (ItemKind::Other, "Other files"),
    ] {
        if let Some(count) = counts.get(&kind) {
            table.push(vec![label.into(), count.to_string()]);
        }
    }
    if plan.converted() > 0 {
        table.push(vec!["To encode".into(), plan.converted().to_string()]);
        let untouched = counts.get(&ItemKind::Audio).copied().unwrap_or(0) - plan.converted();
        if untouched > 0 {
            table.push(vec!["Copied as they are".into(), untouched.to_string()]);
        }
    }
    table.push(vec![
        match plan.size_is_estimated() {
            true => "Size (estimated)".into(),
            false => "Size".to_string(),
        },
        text::format_size(plan.total_bytes()),
    ]);
    print!("{}", table.render());
    println!(
        "  {}",
        ui::dim(&format!(
            "to {}",
            ui::literal(&destination.to_string_lossy())
        ))
    );
    if plan.size_is_estimated() {
        println!(
            "  {}",
            ui::dim("what an encoder produces is not known until it has: the size is a guess")
        );
    }
    // Said plainly, because it is the one thing about a conversion that
    // surprises people: a library that is half MP3 already comes out half
    // untouched, and a silent skip would look like files had been lost.
    let audio = counts.get(&ItemKind::Audio).copied().unwrap_or(0);
    if plan.converted() > 0 && plan.converted() < audio {
        println!(
            "  {}",
            ui::dim("what is already compressed is copied rather than encoded a second time")
        );
    }
    // And the case where *nothing* is encoded, which is the same silence seen
    // from the other side: `--compress mp3` over a selection that is already
    // MP3 did its job perfectly and said nothing at all about it, leaving the
    // option looking ignored. It was honoured; it simply had nothing to do.
    if recipe.convert.is_some() && plan.converted() == 0 && audio > 0 {
        println!(
            "  {}",
            ui::yellow(
                "nothing here needs encoding: every track is already compressed, \
                       or already in that format"
            )
        );
    }
    // Said plainly and once, rather than left for a player to notice: an
    // embedded cover or an extended tag an encode is about to drop is data
    // lost silently unless something here says so.
    if plan.covers_the_target_cannot_hold > 0 {
        let target = recipe.convert.map(Target::extension).unwrap_or_default();
        println!(
            "  {}",
            ui::yellow(&format!(
                "{} will lose its embedded cover: .{target} cannot carry a picture stream",
                ui::plural(plan.covers_the_target_cannot_hold, "file")
            ))
        );
    }
    if plan.tags_the_target_cannot_hold > 0 {
        println!(
            "  {}",
            ui::yellow(&format!(
                "{} will lose a tag wav's fixed vocabulary has no room for \
                       (composer, album artist, disc or publisher)",
                ui::plural(plan.tags_the_target_cannot_hold, "file")
            ))
        );
    }
    if restrict {
        println!(
            "  {}",
            ui::dim("this destination refuses some characters: names are adapted")
        );
    }

    // Renames are listed, not counted. A copy whose names differ from the
    // library is a copy nobody can compare against the original, and "37 files
    // renamed" is not something anyone can act on.
    if !plan.renamed.is_empty() {
        println!("{}", ui::section("Renamed"));
        let mut t = Table::new(&["In the library", "On the destination"]);
        for renamed in plan.renamed.iter().take(20) {
            t.push(vec![
                ui::literal(&renamed.from.to_string_lossy()),
                ui::literal(&renamed.to.to_string_lossy()),
            ]);
        }
        print!("{}", t.render());
        if plan.renamed.len() > 20 {
            println!(
                "  {}",
                ui::dim(&format!("… and {} more", plan.renamed.len() - 20))
            );
        }
    }

    if !plan.rootless.is_empty() {
        println!("{}", ui::section("No tree to keep"));
        println!(
            "  {}",
            ui::yellow(&format!(
                "{} under no watched folder, and so with no place in the copy",
                ui::plural(plan.rootless.len(), "file")
            ))
        );
        for path in plan.rootless.iter().take(5) {
            println!("      {}", ui::dim(&ui::literal(&path.to_string_lossy())));
        }
    }
}

/// Refuses a copy that cannot fit, before writing the first byte.
///
/// Filling a card to the last byte and failing on the final album is a waste of
/// twenty minutes that one `statvfs`-shaped question could have avoided. The
/// answer is approximate — other things may be writing to the same volume — so
/// it refuses only when the shortfall is plain.
fn room_for(plan: &Plan, destination: &Path, args: &Args, threads: usize) -> Res {
    room_for_available(plan, destination, args, threads, free_space(destination))
}

fn room_for_available(
    plan: &Plan,
    destination: &Path,
    args: &Args,
    threads: usize,
    free: Option<u64>,
) -> Res {
    let Some(free) = free else {
        return Ok(());
    };
    let needed = pending_bytes(plan, destination, args, threads)?;
    if needed <= free {
        return Ok(());
    }
    Err(format!(
        "not enough room: {} to copy, {} free on {}.\n\
         Narrow the selection with --query, or free some space.",
        text::format_size(needed),
        text::format_size(free),
        destination.display()
    )
    .into())
}

/// Space for outputs still to write, plus concurrent generated comparisons.
/// Existing plain files need no temporary output when they are skipped or
/// refused; verifying converted or selected DFF files needs temporary space, released
/// after each comparison rather than accumulated for the whole selection.
fn pending_bytes(
    plan: &Plan,
    destination: &Path,
    args: &Args,
    threads: usize,
) -> Result<u64, String> {
    let mut needed = 0u64;
    let mut comparisons = Vec::new();
    for item in &plan.items {
        match std::fs::symlink_metadata(destination.join(&item.relative)) {
            Ok(metadata) if !metadata.is_file() || metadata.file_type().is_symlink() => {
                return Err(format!(
                    "{}: output is not an ordinary file",
                    item.relative.display()
                ));
            }
            Ok(_) if !args.has("replace") => {
                if (item.convert.is_some() || item.sacd.is_some()) && args.has("verify-existing") {
                    comparisons.push(item.size);
                }
            }
            Ok(_) => needed = needed.saturating_add(item.size),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                needed = needed.saturating_add(item.size);
            }
            Err(error) => return Err(format!("{}: {error}", item.relative.display())),
        }
    }
    comparisons.sort_unstable_by(|left, right| right.cmp(left));
    Ok(comparisons
        .into_iter()
        .take(threads)
        .fold(needed, u64::saturating_add))
}

/// Bytes free on the volume holding a folder, when the platform will say.
///
/// `None` rather than a guess when it will not: refusing a copy on a number
/// nobody produced would be worse than not checking.
fn free_space(destination: &Path) -> Option<u64> {
    // POSIX output keeps long filesystem names on the data row and omits the
    // extra inode columns some platforms include by default.
    let output = std::process::Command::new("df")
        .args(["-P", "-k"])
        .arg(destination)
        .env("LC_ALL", "C")
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    parse_available_space(&String::from_utf8_lossy(&output.stdout))
}

fn parse_available_space(output: &str) -> Option<u64> {
    let columns: Vec<_> = output.lines().nth(1)?.split_ascii_whitespace().collect();
    // Both names can contain spaces and look like numeric columns. Only a
    // unique match gives us a space estimate to refuse a copy on.
    let mut candidates = columns.windows(6).filter_map(|columns| {
        let [_, blocks, used, available, capacity, _] = columns else {
            return None;
        };
        blocks.parse::<u64>().ok()?;
        used.parse::<u64>().ok()?;
        capacity.strip_suffix('%')?.parse::<u64>().ok()?;
        available.parse::<i128>().ok()
    });
    let available = candidates.next()?;
    if candidates.next().is_some() {
        return None;
    }
    u64::try_from(available.max(0)).ok()?.checked_mul(1024)
}

/// How many files to work on at once, which is not the same question when the
/// run is encoding as when it is only copying.
///
/// **Encoding is arithmetic; copying is a queue at a device.** With
/// `--compress`, each file is an ffmpeg encode — seconds of CPU that no other
/// file waits on, and running one at a time leaves most of the machine idle.
/// A plain copy is the opposite: the destination is usually *one* card, one
/// stick, one slow drive, and several writers on it do not go faster — they
/// seek against each other, and on cheap flash they go markedly slower.
/// `--verify` makes that worse still by reading back what was just written.
///
/// So the default follows the work: parallel when there is something to encode,
/// one at a time when there is not. `--threads` overrides it in both
/// directions, for the person copying to an NVMe or encoding on a laptop they
/// still want to use.
fn workers(
    args: &Args,
    recipe: &Recipe,
    total: usize,
) -> Result<usize, Box<dyn std::error::Error>> {
    let asked = args.number_or("threads", 0)?;
    if asked > 0 {
        return Ok(asked.min(total.max(1)));
    }
    match recipe.convert.is_some() {
        true => Ok(aede_core::scan::resolve_threads(0).min(total.max(1))),
        false => Ok(1),
    }
}

/// Writes the plan, saying where it is as it goes.
fn run(
    plan: &Plan,
    destination: &Path,
    args: &Args,
    recipe: &Recipe,
    ffmpeg: Option<&str>,
    threads: usize,
) -> Res {
    let verify = args.has("verify");
    let replace = args.has("replace");
    let verify_existing = args.has("verify-existing");
    let interactive = ui::is_interactive();
    let total = plan.items.len();

    let (playlists, mut transfers): (Vec<_>, Vec<_>) =
        plan.items.iter().partition(|item| item.contents.is_some());
    let transfer_count = transfers.len();
    // Taken in reverse so that popping from the back walks the plan forwards,
    // which is what makes the progress line agree with the folder tree being
    // filled — a run that jumps about looks like it is doing something else.
    transfers.reverse();
    let queue = Mutex::new(transfers);
    let counts = Mutex::new((0usize, 0usize)); // copied, skipped
    let failures: Mutex<Vec<(PathBuf, String)>> = Mutex::new(Vec::new());
    let audio_failed = AtomicBool::new(false);
    let done = AtomicUsize::new(0);
    let transfer = |item: &Item| {
        match write_one(
            item,
            destination,
            verify,
            replace,
            verify_existing,
            recipe,
            ffmpeg,
        ) {
            Ok(copy::Wrote::Copied) => {
                counts.lock().unwrap_or_else(|e| e.into_inner()).0 += 1;
            }
            Ok(copy::Wrote::Skipped) => {
                counts.lock().unwrap_or_else(|e| e.into_inner()).1 += 1;
            }
            // Partial transfers keep completed files so a later copy can resume.
            Err(reason) => {
                if item.kind == ItemKind::Audio {
                    audio_failed.store(true, Ordering::Relaxed);
                }
                failures
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push((item.source.clone(), reason));
            }
        }
        done.fetch_add(1, Ordering::Relaxed);
    };

    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                // A poisoned lock must not strand the rest of the plan:
                // one file that panicked is not a reason to stop copying.
                while let Some(item) = super::take_queued(&queue) {
                    transfer(item);
                }
            });
        }
        if !interactive {
            return;
        }
        let mut last = usize::MAX;
        while done.load(Ordering::Relaxed) < transfer_count {
            let current = done.load(Ordering::Relaxed);
            if current != last && current.is_multiple_of(REDRAW_EVERY) {
                last = current;
                print!("\r  {current}/{total}   ");
                let _ = std::io::stdout().flush();
            }
            std::thread::sleep(std::time::Duration::from_millis(60));
        }
    });
    // A playlist describes the complete selection. Keep the previous playlist
    // after an audio failure so a later resume can publish the complete version.
    if audio_failed.load(Ordering::Relaxed) {
        failures
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .extend(playlists.into_iter().map(|item| {
                (
                    item.relative.clone(),
                    "playlist was not updated because the audio transfer is incomplete".into(),
                )
            }));
    } else {
        for item in playlists {
            transfer(item);
        }
    }
    if interactive {
        println!("\r  {total}/{total}   ");
    }

    let (copied, skipped) = counts.into_inner().unwrap_or_else(|e| e.into_inner());
    let mut failures = failures.into_inner().unwrap_or_else(|e| e.into_inner());
    // Sorted, because the order several threads finish in is not an order:
    // the same run twice must report the same list in the same sequence.
    failures.sort();

    println!("{}", ui::section("Copied"));
    let mut table = Table::plain(2).align(1, Align::Right);
    table.push(vec!["Written".into(), copied.to_string()]);
    if skipped > 0 {
        table.push(vec!["Already there".into(), skipped.to_string()]);
    }
    if !failures.is_empty() {
        table.push(vec!["Failed".into(), failures.len().to_string()]);
    }
    print!("{}", table.render());
    if verify {
        println!(
            "  {}",
            ui::dim(
                "new plain files were compared byte for byte; converted audio was checked for readable duration"
            )
        );
    }
    if verify_existing {
        println!(
            "  {}",
            ui::dim(
                "existing plain bytes and freshly encoded comparison outputs were checked before skipping"
            )
        );
    }
    if skipped > 0 && !verify_existing {
        println!(
            "  {}",
            ui::dim(
                "what was already there at the right size was left alone — \
                    --replace writes it again"
            )
        );
    }

    if !failures.is_empty() {
        println!("{}", ui::section("Failed"));
        let mut t = Table::new(&["File", "Reason"]).path_limit(0, 50);
        for (path, reason) in failures.iter().take(20) {
            t.push(vec![
                ui::literal(&path.to_string_lossy()),
                ui::literal(reason),
            ]);
        }
        print!("{}", t.render());
        // A run that lost files must not report success: a script that copies
        // to a card and then wipes the source has to be able to tell.
        return Err(format!("{} could not be copied", ui::plural(failures.len(), "file")).into());
    }
    Ok(())
}

fn write_one(
    item: &Item,
    destination: &Path,
    verify: bool,
    replace: bool,
    verify_existing: bool,
    recipe: &Recipe,
    ffmpeg: Option<&str>,
) -> Result<copy::Wrote, String> {
    copy::validate_destination(destination, &item.relative)?;
    let target = destination.join(&item.relative);
    if let Some(contents) = &item.contents {
        if target.exists() && !replace {
            if copy::file_matches_bytes(&target, contents.as_bytes())? {
                return Ok(copy::Wrote::Skipped);
            }
            return Err(format!(
                "{}: existing playlist differs; use --replace to refresh it",
                target.display()
            ));
        }
        let temporary = copy::TemporaryOutput::new_below(destination, &item.relative)?;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(temporary.path())
            .map_err(|error| error.to_string())?;
        file.write_all(contents.as_bytes())
            .map_err(|error| error.to_string())?;
        if verify {
            // Windows requires write access to flush buffered file contents.
            file.sync_all().map_err(|error| error.to_string())?;
        }
        drop(file);
        if verify && !copy::file_matches_bytes(temporary.path(), contents.as_bytes())? {
            return Err(format!(
                "{}: written playlist does not match its planned text",
                target.display()
            ));
        }
        copy::validate_destination(destination, &item.relative)?;
        publish(temporary, replace)?;
        return Ok(copy::Wrote::Copied);
    }
    if let Some(member) = &item.image_member {
        copy::validate_source(&item.source)?;
        if let (Ok(source), Ok(destination)) = (item.source.canonicalize(), target.canonicalize())
            && source == destination
        {
            return Err("an image member export must not replace its physical source image".into());
        }
        let mut source_guard =
            aede_core::data_image::Reader::open(&item.source, member).map_err(|e| e.to_string())?;
        let existing = std::fs::symlink_metadata(&target).ok();
        if !replace
            && !verify_existing
            && let Some(metadata) = &existing
        {
            source_guard
                .validate_source(&item.source)
                .map_err(|e| e.to_string())?;
            return if metadata.is_file()
                && !metadata.file_type().is_symlink()
                && if item.convert.is_some() {
                    metadata.len() > 0
                } else {
                    metadata.len() == member.size
                } {
                Ok(copy::Wrote::Skipped)
            } else {
                Err(
                    "existing image-member export differs; use --replace or --verify-existing"
                        .into(),
                )
            };
        }
        if item.convert.is_none() && verify_existing && !replace && existing.is_some() {
            let matches = copy::image_member_matches(&mut source_guard, &target)?;
            source_guard
                .validate_source(&item.source)
                .map_err(|e| e.to_string())?;
            return if matches {
                Ok(copy::Wrote::Skipped)
            } else {
                Err("existing output differs from the selected image member".into())
            };
        }
        let temporary = copy::TemporaryOutput::new_below(destination, &item.relative)?;
        if item.convert.is_some() {
            let source =
                aede_core::data_image::Materialized::open(&item.source, &member.path, member.size)
                    .map_err(|e| e.to_string())?;
            let mut staged = item.clone();
            staged.image_member = None;
            staged.source = source.path().to_path_buf();
            staged.relative = PathBuf::from(
                temporary
                    .path()
                    .file_name()
                    .ok_or("invalid staged output name")?,
            );
            // This target is inside a fresh private directory. Only eventual
            // publication to the user's destination needs the chosen policy.
            write_one(
                &staged,
                temporary
                    .path()
                    .parent()
                    .ok_or("invalid staged output folder")?,
                verify || verify_existing,
                true,
                false,
                recipe,
                ffmpeg,
            )?;
        } else {
            copy::export_image_member(&item.source, member, temporary.path())?;
            if (verify || verify_existing)
                && !copy::image_member_matches(&mut source_guard, temporary.path())?
            {
                return Err("written output differs from the selected image member".into());
            }
        }
        copy::validate_destination(destination, &item.relative)?;
        if verify_existing && !replace && existing.is_some() {
            return check_existing_derivative(
                temporary.path(),
                &target,
                || {
                    source_guard
                        .validate_source(&item.source)
                        .map_err(|e| e.to_string())
                },
                "existing output differs from this selected image member and recipe",
            );
        }
        source_guard
            .validate_source(&item.source)
            .map_err(|e| e.to_string())?;
        publish(temporary, replace)?;
        return Ok(copy::Wrote::Copied);
    }
    if let Some(selection) = item.sacd {
        let existing = std::fs::symlink_metadata(&target).ok();
        if !replace
            && !verify_existing
            && let Some(metadata) = &existing
        {
            let current_size = copy::current_sacd_size(&item.source, selection)?;
            return if metadata.is_file()
                && !metadata.file_type().is_symlink()
                && if item.convert.is_some() {
                    metadata.len() > 0
                } else {
                    metadata.len() == current_size
                } {
                Ok(copy::Wrote::Skipped)
            } else {
                Err("existing SACD export differs; use --replace or --verify-existing".into())
            };
        }
        let source_stamp = std::fs::metadata(&item.source)
            .map_err(|error| format!("{}: {error}", item.source.display()))?;
        let temporary = copy::TemporaryOutput::new_below(destination, &item.relative)?;
        match item.convert {
            None => {
                copy::export_sacd(&item.source, selection, temporary.path())?;
            }
            Some(target) => copy::export_sacd_pcm_with_rate(
                &item.source,
                selection,
                temporary.path(),
                target,
                ffmpeg,
                recipe.dsd_pcm_rate,
            )?,
        }
        if verify || verify_existing {
            transcode::verify(temporary.path(), Some(selection.duration_ms()))?;
        }
        copy::validate_destination(destination, &item.relative)?;
        if verify_existing && !replace && existing.is_some() {
            return check_existing_derivative(
                temporary.path(),
                &target,
                || copy::validate_source_snapshot(&item.source, &source_stamp),
                "existing SACD export differs from the selected source",
            );
        }
        copy::validate_source_snapshot(&item.source, &source_stamp)?;
        publish(temporary, replace)?;
        return Ok(copy::Wrote::Copied);
    }
    let Some(format) = item.convert else {
        return copy::copy_one_checked_below(
            &item.source,
            destination,
            &item.relative,
            item.size,
            verify,
            replace,
            verify_existing,
        );
    };
    // A file already there is left alone, as in a plain copy — but the test
    // cannot be the size, which for an encoder's output is a guess. Existence
    // and a non-empty length is what can honestly be checked, so
    // complete-looking outputs can resume without encoding, and --replace
    // explicitly refreshes an empty output or a changed recipe.
    if !replace && !verify_existing && encoded_output_is_present(&target) {
        return Ok(copy::Wrote::Skipped);
    }
    if !replace && !verify_existing && target.exists() {
        return Err(format!(
            "{}: existing encoded output is empty; use --replace to refresh it",
            target.display()
        ));
    }
    let source_stamp = std::fs::metadata(&item.source)
        .map_err(|error| format!("{}: {error}", item.source.display()))?;
    let properties = aede_core::tags::read(&item.source)
        .map_err(|error| format!("{}: {error}", item.source.display()))?
        .properties;
    if !properties.lossless {
        return Err(format!(
            "{}: source is no longer lossless; run aede scan and retry",
            item.source.display()
        ));
    }
    copy::validate_source_snapshot(&item.source, &source_stamp)?;
    let ffmpeg = if format == Target::Wav && properties.codec == "dsd" {
        ffmpeg.unwrap_or("")
    } else {
        ffmpeg.ok_or("no encoder")?
    };
    let temporary = copy::TemporaryOutput::new_below(destination, &item.relative)?;
    transcode::convert_with_dsd_rate(
        ffmpeg,
        &item.source,
        temporary.path(),
        format,
        recipe.quality,
        recipe.dsd_pcm_rate,
    )?;
    if verify || verify_existing {
        transcode::verify(temporary.path(), properties.duration_ms)?;
    }
    copy::validate_destination(destination, &item.relative)?;
    if verify_existing && !replace && target.exists() {
        return check_existing_derivative(
            temporary.path(),
            &target,
            || copy::validate_source_snapshot(&item.source, &source_stamp),
            &format!(
                "{}: existing content differs from this source and encoding recipe; use --replace to refresh it",
                target.display()
            ),
        );
    }
    copy::validate_source_snapshot(&item.source, &source_stamp)?;
    publish(temporary, replace)?;
    Ok(copy::Wrote::Copied)
}

fn check_existing_derivative(
    staged: &Path,
    destination: &Path,
    confirm_source: impl FnOnce() -> Result<(), String>,
    mismatch: &str,
) -> Result<copy::Wrote, String> {
    let matches = copy::files_match(staged, destination)?;
    confirm_source()?;
    if matches {
        Ok(copy::Wrote::Skipped)
    } else {
        Err(mismatch.to_owned())
    }
}

/// The native DSD-to-WAV profile has no external encoder requirement.
fn native_wave(item: &Item) -> Result<bool, String> {
    if item.convert != Some(Target::Wav) {
        return Ok(false);
    }
    if item.sacd.is_some() {
        return Ok(true);
    }
    if let Some(member) = &item.image_member {
        return Ok(member.codec == "dsd");
    }
    copy::validate_source(&item.source)?;
    Ok(aede_core::tags::read(&item.source)
        .map_err(|e| e.to_string())?
        .properties
        .codec
        == "dsd")
}

/// The nonempty ordinary-file resume heuristic.
fn encoded_output_is_present(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_file() && metadata.len() > 0)
}

fn publish(temporary: copy::TemporaryOutput, replace: bool) -> Result<(), String> {
    if replace {
        temporary.publish()
    } else {
        temporary.publish_new()
    }
}

#[cfg(test)]
#[path = "copy_tests.rs"]
mod tests;
