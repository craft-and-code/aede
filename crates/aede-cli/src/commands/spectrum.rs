//! The `spectrum` command: a spectrogram beside every track.
//!
//! It reads the *catalog*, not the disk, even though it is given folders: the
//! catalog already knows which files are audio, what they claim to be, and
//! when they were last read. Walking the filesystem again would be a second
//! answer to a question already answered, and the two would drift.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use aede_core::model::Catalog;
use aede_core::{ffmpeg, spectrum};

use super::{Res, load};
use crate::args::Args;
use crate::ui::{self, Align, Table};

/// The size used when `--size` is not given.
///
/// Shared standard plot, 1200×627, with a green palette and lossless PNG.
/// The legacy Half variant remains an API/CLI compatibility spelling.
pub const DEFAULT_SIZE: spectrum::Size = spectrum::Size::Half;

pub fn spectrum(args: &Args) -> Res {
    let requested_threads = args.number_or("threads", 0)?;
    let catalog = load(args)?;
    let mut drawing = args
        .value("spectrum-settings")
        .map(spectrum::settings::Settings::parse)
        .transpose()?
        .unwrap_or_default();
    let scope = super::scope_of(args, &catalog)?;
    let redraw_everything = args.has("full");
    let dry_run = args.has("dry-run");
    let size = match args.value("size") {
        Some(text) => spectrum::Size::parse(text).ok_or_else(|| {
            format!("--size takes standard, full or the legacy half alias; \"{text}\" is neither")
        })?,
        None => DEFAULT_SIZE,
    };

    if args.value("size").is_some() {
        (drawing.width, drawing.height) = size.dimensions();
    }
    let work = to_draw(&catalog, &scope, true)
        .into_iter()
        .filter(|file| {
            redraw_everything
                || if args.value("spectrum-settings").is_none() {
                    spectrum::out_of_date(&file.0, &file.1)
                } else {
                    spectrum::out_of_date_with_settings(&file.0, &file.1, &drawing)
                }
        })
        .collect::<Vec<_>>();
    println!("{}", ui::section("Spectrograms"));
    if work.is_empty() {
        let held = catalog
            .files
            .iter()
            .any(|f| super::in_scope(&f.path, &scope));
        println!(
            "  {}",
            match held {
                // The ordinary answer on the second run, and it has to read as
                // a result rather than as an empty screen: nothing was drawn
                // *because* nothing needed drawing.
                true => ui::green("every picture is already there and up to date"),
                false => ui::yellow("no track of the catalog is in that folder"),
            }
        );
        return Ok(());
    }
    println!(
        "  {}",
        ui::dim(&format!(
            "plot: {} × {} pixels, {} palette; --full redraws all current pictures",
            drawing.width, drawing.height, drawing.palette
        ))
    );

    if dry_run {
        let mut t = Table::new(&["Picture", "Track"]);
        for (audio, picture, _) in work.iter().take(20) {
            t.push(vec![
                ui::literal(&picture.display().to_string()),
                ui::literal(aede_core::text::file_name(&audio.display().to_string())),
            ]);
        }
        print!("{}", t.render());
        if work.len() > 20 {
            println!("{}", ui::dim(&format!("  … and {} more", work.len() - 20)));
        }
        println!("  {}", ui::dim(&format!("{} to draw", work.len())));
        return Ok(());
    }

    // Resolve only when the selected native source requires compatibility.
    let program = OnceLock::new();
    let total = work.len();
    let threads = aede_core::scan::resolve_threads(requested_threads).min(total.max(1));
    draw_pictures(work, threads, |audio, picture, title| {
        spectrum::render_with_settings(audio, picture, &drawing, Some(title), &|| false, &|| {
            program
                .get_or_init(ffmpeg::find)
                .clone()
                .ok_or_else(|| ffmpeg::missing("decoding this spectrogram format"))
        })
    })
}

fn draw_pictures(
    work: Vec<(PathBuf, PathBuf, String)>,
    threads: usize,
    draw: impl Fn(&Path, &Path, &str) -> Result<(), String> + Sync,
) -> Res {
    let total = work.len();
    let queue = Mutex::new(work);
    let failures: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
    let done = AtomicUsize::new(0);

    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                // A poisoned lock must not abandon the rest of the work:
                // one renderer that panicked is not a reason to stop drawing.
                while let Some((audio, picture, title)) = super::take_queued(&queue) {
                    if let Err(said) = draw(&audio, &picture, &title) {
                        failures
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .push((audio.display().to_string(), said));
                    }
                    done.fetch_add(1, Ordering::Relaxed);
                }
            });
        }
        // The main thread only reports progress, so no picture waits on a
        // terminal write.
        let mut last = usize::MAX;
        while done.load(Ordering::Relaxed) < total {
            let current = done.load(Ordering::Relaxed);
            if current != last {
                last = current;
                print!("\r  drawing: {current}/{total}   ");
                let _ = std::io::Write::flush(&mut std::io::stdout());
            }
            std::thread::sleep(std::time::Duration::from_millis(80));
        }
    });
    println!("\r  drawing: {total}/{total}   ");

    let failures = failures.into_inner().unwrap_or_else(|e| e.into_inner());
    let drawn = total - failures.len();

    let mut t = Table::plain(2).align(1, Align::Right);
    t.push(vec!["Drawn".into(), drawn.to_string()]);
    if !failures.is_empty() {
        t.push(vec!["Failed".into(), failures.len().to_string()]);
    }
    print!("{}", t.render());

    if !failures.is_empty() {
        super::print_failure_table("What could not be drawn", "File", &failures);
        if failures.len() > 20 {
            println!(
                "{}",
                ui::dim(&format!("  … and {} more", failures.len() - 20))
            );
        }
        return Err(format!("{} spectrogram(s) could not be drawn", failures.len()).into());
    }
    Ok(())
}

/// The pictures that have to be drawn: `(track, picture, title)`.
///
/// Everything already drawn and still current is left out here rather than
/// skipped later, so the count on screen is the work and not the library.
fn to_draw(
    catalog: &Catalog,
    scope: &[String],
    everything: bool,
) -> Vec<(PathBuf, PathBuf, String)> {
    catalog
        .files
        .iter()
        .filter(|file| super::in_scope(&file.path, scope))
        .filter_map(|file| {
            let audio = PathBuf::from(&file.path);
            let picture = spectrum::picture_for(&audio);
            let wanted = everything || spectrum::out_of_date(&audio, &picture);
            wanted.then(|| {
                let title = file
                    .tags
                    .get("title")
                    .and_then(|values| values.first())
                    .cloned()
                    .unwrap_or_default();
                (audio, picture, title)
            })
        })
        .collect()
}

#[cfg(test)]
#[path = "spectrum_tests.rs"]
mod tests;
