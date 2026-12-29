//! The `check` command: verify that the files are still what they were.
//!
//! Deliberately opt-in. A verdict needs all supported checksums across the
//! selected streams, within the verifier's read budget. Storage throughput and
//! file sizes determine the cost; a metadata `scan` does not perform this work
//! on its own.
//!
//! The verdict is stored per file and survives across scans, so the cost is
//! paid once: only files that are new, or that changed, come back without one.
//! It is also saved as the work goes, so an interrupted run keeps what it
//! established and the next one carries on where it stopped.

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use aede_core::audit::integrity::{self, Verdict};
use aede_core::clock::now_seconds;
use aede_core::model::{Catalog, Id, IntegrityRecord};
use aede_core::{conclusions, store, text};

#[path = "check_decode.rs"]
mod decode;

use super::{Res, data_dir, load};
use crate::args::Args;
use crate::ui::{self, Align, Table};

/// Above this many files, the run is worth announcing before it starts.
const LONG_RUN: usize = 500;

/// Files verified between two saves.
///
/// Small enough that an interruption costs little, large enough that writing
/// the catalog stays a rounding error next to reading the audio.
const SAVE_EVERY: usize = 250;

pub fn check(args: &Args) -> Res {
    if args.has("decode-test") && args.has("threads") {
        return Err(
            "--threads does not apply to --decode-test: full decoding runs one file at a time"
                .into(),
        );
    }
    if args.has("json") && !args.has("decode-test") {
        return Err("--json requires --decode-test for check".into());
    }
    if args.has("decode-test") {
        let catalog = super::load_catalog(args, store::load_catalog_only)?;
        let mut scope = Vec::new();
        for raw in &args.positionals {
            // An admitted file may disappear before the worker reaches it.
            // Keep its exact selector so decoding can report its own verdict.
            if catalog.files.iter().any(|file| file.path == *raw) {
                scope.push(raw.clone());
            } else {
                scope.extend(super::scope_from(std::slice::from_ref(raw), &catalog)?);
            }
        }
        return decode::run(&catalog, &scope, args.has("json"));
    }

    let conclusions_file = conclusions::conclusions_path(&data_dir(args));
    let mut catalog = load(args)?;
    // A folder given on the command line restricts the work to it. Verifying a
    // whole library at once is the kind of thing one wants to try on a corner
    // first.
    let scope = super::scope_of(args, &catalog)?;
    let requested_threads = args.number_or("threads", 0)?;
    let queue = to_verify(&catalog, &scope, args.has("full"));

    // Nothing to read is not nothing to say. The command answers "are my files
    // intact?", and it used to withhold that answer precisely when the work was
    // already done — leaving the user with "every file already has a verdict"
    // and no way to learn which verdict.
    if queue.is_empty() {
        report(&catalog, &scope, 0, None, Vec::new());
        return Ok(());
    }

    announce(&catalog, &queue);

    let started = Instant::now();
    let total = queue.len();
    let done = AtomicUsize::new(0);
    let mut failures: Vec<(String, String)> = Vec::new();
    let now = now_seconds();
    let threads = resolve_threads(requested_threads);
    let interactive = ui::is_interactive();

    // One batch at a time, each saved before the next starts: a run stopped
    // half-way keeps everything it verified.
    for batch in queue.chunks(SAVE_EVERY) {
        let pending = Mutex::new(batch.to_vec());
        let results: Mutex<Vec<(Id, IntegrityRecord)>> = Mutex::new(Vec::new());
        let batch_failures: Mutex<Vec<(Id, String, String)>> = Mutex::new(Vec::new());
        let current = &catalog;

        std::thread::scope(|scope| {
            for _ in 0..threads.min(batch.len()) {
                scope.spawn(|| {
                    while let Some((id, path)) = super::take_queued(&pending) {
                        let report = current
                            .file(id)
                            .ok_or(aede_core::tags::TagError::Malformed(
                                "missing catalogued file",
                            ))
                            .and_then(|file| integrity::check_catalogued(current, file));
                        match report {
                            Ok(report) => {
                                let record = IntegrityRecord {
                                    verdict: report.verdict,
                                    method: report.method.to_string(),
                                    checked_at: now,
                                };
                                results
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .push((id, record));
                            }
                            // Being unreadable is not a verdict on the audio:
                            // the file keeps no verdict and is reported apart.
                            Err(error) => batch_failures
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .push((id, path.to_string_lossy().to_string(), error.to_string())),
                        }
                        // Redrawn every few files: often enough to look alive,
                        // rarely enough not to interleave between threads.
                        let count = done.fetch_add(1, Ordering::Relaxed) + 1;
                        if interactive && (count.is_multiple_of(4) || count == total) {
                            print!("\r  {count}/{total}   ");
                            use std::io::Write;
                            let _ = std::io::stdout().flush();
                        }
                    }
                });
            }
        });

        for (id, record) in results.into_inner().unwrap_or_else(|e| e.into_inner()) {
            if let Some(file) = catalog.files.get_mut(id as usize) {
                file.integrity = Some(record);
            }
        }
        for (id, path, error) in batch_failures
            .into_inner()
            .unwrap_or_else(|e| e.into_inner())
        {
            // A failed explicit recheck cannot leave a reusable old verdict:
            // the report would still count it as intact and the next ordinary
            // run would skip it. Keep other conclusions and unattempted files.
            if let Some(file) = catalog.files.get_mut(id as usize) {
                file.integrity = None;
            }
            failures.push((path, error));
        }
        conclusions::save_integrity(&catalog, batch.iter().map(|(id, _)| *id), &conclusions_file)?;
    }
    if interactive {
        println!("\r  {total}/{total}   ");
    }

    report(
        &catalog,
        &scope,
        total,
        Some(started.elapsed().as_millis()),
        failures,
    );
    Ok(())
}

fn to_verify(catalog: &Catalog, scope: &[String], full: bool) -> Vec<(Id, PathBuf)> {
    catalog
        .files
        .iter()
        .filter(|file| super::in_scope(&file.path, scope))
        // By default only what has no verdict yet, which is what makes a second
        // run cheap. `--full` re-reads everything, for a disk under suspicion.
        .filter(|file| full || file.integrity.is_none())
        .map(|file| (file.id, PathBuf::from(&file.path)))
        .collect()
}

/// Says what is about to happen, in volume rather than in a predicted time: how
/// long it takes depends on the disk, and a wrong estimate is worse than none.
fn announce(catalog: &Catalog, queue: &[(Id, PathBuf)]) {
    let bytes: u64 = queue
        .iter()
        .filter_map(|(id, _)| catalog.file(*id))
        .map(|f| f.size)
        .fold(0, u64::saturating_add);
    println!(
        "{} {}",
        ui::bold("Verifying"),
        ui::dim(&format!(
            "{} to read, {}",
            ui::plural(queue.len(), "file"),
            text::format_size(bytes)
        ))
    );
    if queue.len() >= LONG_RUN {
        println!(
            "  {}",
            ui::yellow("this reads every byte: minutes on an SSD, longer on a mechanical disk")
        );
        println!("  {}", ui::dim(&interruption_hint()));
    }
}

/// What an interrupted run actually keeps.
///
/// A batch is only committed to the conclusions store once every file in it is done
/// (see the loop in [`check`]), so a `Ctrl-C` mid-batch loses that whole
/// batch, not just the file being read at that instant. Saying "saved as
/// the run goes" without naming the batch size overstates that guarantee —
/// which is exactly what decides whether someone lets the interrupt through.
fn interruption_hint() -> String {
    format!(
        "stopping it is safe — verdicts are saved every {SAVE_EVERY} files, so at most the batch in progress is lost"
    )
}

/// The state of the library, and what this run did to reach it.
///
/// The two are separate on purpose. The table describes **every file in
/// scope**, whatever run established each verdict; the line under it describes
/// **this run**. Reading "137 files to read" and then "1304 intact" as one
/// figure is the confusion that follows from mixing them, and the shape does
/// not change when there was nothing to read: a command that answers in a
/// different form depending on the result is a command you cannot learn.
fn report(
    catalog: &Catalog,
    scope: &[String],
    read: usize,
    elapsed_ms: Option<u128>,
    mut failures: Vec<(String, String)>,
) {
    let (mut intact, mut nothing, mut unchecked) = (0usize, 0usize, 0usize);
    let mut damaged = Vec::new();
    for file in catalog
        .files
        .iter()
        .filter(|f| super::in_scope(&f.path, scope))
    {
        let Some(record) = &file.integrity else {
            unchecked += 1;
            continue;
        };
        // An offline or changed source cannot contribute a current verdict.
        // Keep its historical result for the original source or a later scan.
        let observed = std::fs::metadata(&file.path)
            .map_err(aede_core::tags::TagError::from)
            .and_then(|metadata| integrity::validate_catalogued_metadata(catalog, file, &metadata));
        if let Err(error) = observed {
            failures.push((file.path.clone(), error.to_string()));
            unchecked += 1;
            continue;
        }
        match &record.verdict {
            Verdict::Intact => intact += 1,
            Verdict::Damaged { detail } => damaged.push((&file.path, detail)),
            Verdict::NothingToCheck => nothing += 1,
        }
    }

    println!("{}", ui::section("Integrity"));
    let mut table = Table::plain(2).align(1, Align::Right);
    table.push(vec!["Intact".into(), intact.to_string()]);
    table.push(vec!["Damaged".into(), damaged.len().to_string()]);
    table.push(vec!["No checksum in the file".into(), nothing.to_string()]);
    if unchecked > 0 {
        table.push(vec!["Not verified".into(), unchecked.to_string()]);
    }
    print!("{}", table.render());
    if !scope.is_empty() {
        println!(
            "  {}",
            ui::dim(&format!("in {}", ui::literal(&scope.join(", "))))
        );
    }

    // What this run did, said apart from what the library holds.
    match elapsed_ms {
        Some(ms) => println!(
            "  {}",
            ui::dim(&format!(
                "{} read in {}",
                ui::plural(read, "file"),
                ui::elapsed(ms)
            ))
        ),
        // A scope holding none of the catalog no longer reaches this point:
        // `scope_of` refuses it, for all five commands that take a folder
        // rather than for this one alone. What is left is the empty catalog.
        None if intact + damaged.len() + nothing + unchecked == 0 => {
            println!("  {}", ui::yellow("the catalog holds no file"))
        }
        None if unchecked > 0 => {
            println!(
                "  {}",
                ui::dim("some retained verdicts could not be reused")
            );
        }
        None => {
            println!("  {}", ui::dim("nothing to read: it all has a verdict"));
            println!("  {}", ui::dim("aede check --full verifies them again"));
        }
    }

    if !damaged.is_empty() {
        println!("{}", ui::section("Damaged files"));
        let mut t = Table::new(&["File", "Problem"]).path_limit(0, 60);
        for (path, detail) in damaged {
            t.push(vec![ui::literal(path), ui::literal(detail)]);
        }
        print!("{}", t.render());
        println!(
            "{}",
            ui::dim(
                "  a damaged file cannot be repaired: restore it from a backup or rip it again"
            )
        );
    }

    if !failures.is_empty() {
        super::print_failure_table("Unreadable files", "File", &failures);
    }
}

fn resolve_threads(requested: usize) -> usize {
    if requested > 0 {
        return requested;
    }
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
}

#[cfg(test)]
#[path = "check_tests.rs"]
mod tests;
