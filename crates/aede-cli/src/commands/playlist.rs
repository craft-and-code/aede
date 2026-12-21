//! The `playlist` command: an `.m3u` in every album folder.
//!
//! Same shape as `spectrum`, and for the same reason: the catalog already
//! knows what an album is, which tracks it holds and in what order, and a
//! second answer read off the filesystem would drift from the first. The
//! folders on the command line narrow it; they do not replace it.

#[cfg(test)]
use std::path::PathBuf;

use aede_core::playlist::{self, Style};

use super::{Res, load};
use crate::args::Args;
use crate::ui::{self, Align, Table};

pub fn playlist(args: &Args) -> Res {
    for folder in &args.positionals {
        match std::fs::metadata(folder) {
            Ok(metadata) if metadata.is_dir() => {}
            Ok(_) => return Err(format!("\"{}\" is not a folder", ui::literal(folder)).into()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(format!("\"{}\" does not exist", ui::literal(folder)).into());
            }
            Err(error) => return Err(format!("{}: {error}", ui::literal(folder)).into()),
        }
    }
    let catalog = load(args)?;
    let scope = super::scope_of(args, &catalog)?;
    let style = match args.has("simple") {
        true => Style::Simple,
        false => Style::Extended,
    };

    use playlist::folders::PublicationScope;
    let publication = match args.value("playlist-scope") {
        Some(value) => PublicationScope::parse(value)
            .ok_or("--playlist-scope must be album, artist or both")?,
        None if args.has("artists") => PublicationScope::Both,
        None => PublicationScope::Album,
    };
    if args.has("artists") && publication != PublicationScope::Both {
        return Err("--artists conflicts with --playlist-scope; choose one".into());
    }
    let mut folders = if publication == PublicationScope::Artist {
        Default::default()
    } else {
        albums(&catalog, &scope)
    };
    if publication != PublicationScope::Album {
        for (folder, tracks) in discographies(&catalog, &scope) {
            folders.entry(folder).or_default().extend(tracks);
        }
    }
    let data = super::user_data(args, &catalog)?;
    let selection = aede_core::user::AlbumSelection::new(&data, aede_core::user::LOCAL_USER);
    for (folder, tracks) in &mut folders {
        let had_tracks = !tracks.is_empty();
        selection.retain_tracks(&catalog, tracks);
        if had_tracks && tracks.is_empty() {
            return Err(format!(
                "all tracks in {} are unchecked; no playlists were written",
                folder.display()
            )
            .into());
        }
    }
    let wanted = render_folders(&catalog, folders, style)?;

    println!("{}", ui::section("Playlists"));
    if wanted.is_empty() {
        let message = if publication == PublicationScope::Artist {
            "no artist playlist for that selection"
        } else {
            "no album of the catalog is in that folder"
        };
        println!("  {}", ui::yellow(message));
        return Ok(());
    }

    let mut to_write = Vec::new();
    let mut current = 0;
    let mut failures = Vec::new();
    for (path, text) in wanted {
        match playlist::validate_folder_output(&path) {
            Err(error) => failures.push((path.display().to_string(), error)),
            Ok(()) if playlist::already_says(&path, &text) => current += 1,
            Ok(()) => to_write.push((path, text)),
        }
    }

    let preview = args.has("dry-run");
    let mut written = 0;
    if preview {
        let mut t = Table::new(&["Playlist", "Tracks"]).align(1, Align::Right);
        for (path, text) in to_write.iter().take(20) {
            t.push(vec![
                ui::literal(&path.display().to_string()),
                lines(text).to_string(),
            ]);
        }
        print!("{}", t.render());
        if to_write.len() > 20 {
            println!(
                "{}",
                ui::dim(&format!("  … and {} more", to_write.len() - 20))
            );
        }
    } else {
        for (path, text) in &to_write {
            match playlist::write_atomic(path, text) {
                Ok(()) => written += 1,
                Err(error) => failures.push((path.display().to_string(), error)),
            }
        }
    }
    summarise(
        preview.then_some(to_write.len()),
        written,
        current,
        &failures,
    );
    if failures.is_empty() {
        Ok(())
    } else {
        let operation = if preview { "prepared" } else { "written" };
        Err(format!("{} playlist(s) could not be {operation}", failures.len()).into())
    }
}

#[cfg(test)]
#[path = "playlist_tests.rs"]
mod tests;

fn summarise(
    planned: Option<usize>,
    written: usize,
    current: usize,
    failures: &[(String, String)],
) {
    let mut t = Table::plain(2).align(1, Align::Right);
    if let Some(planned) = planned {
        t.push(vec!["To write".into(), planned.to_string()]);
    } else {
        t.push(vec!["Written".into(), written.to_string()]);
    }
    // Said even when it is the whole answer: a second run over an unchanged
    // library writes nothing, and an empty screen there reads as a failure
    // rather than as "there was nothing to do".
    t.push(vec!["Already up to date".into(), current.to_string()]);
    if !failures.is_empty() {
        t.push(vec!["Failed".into(), failures.len().to_string()]);
    }
    print!("{}", t.render());
    if failures.is_empty() {
        return;
    }
    super::print_failure_table("What could not be written", "Playlist", failures);
}

/// Tracks in a rendered playlist, for the dry run's column.
fn lines(text: &str) -> usize {
    text.lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .count()
}

use aede_core::playlist::folders::{albums, discographies, render_folders};
