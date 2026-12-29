//! Getting the catalog out: JSON, CSV, and playlists.
//!
//! Three formats for three different questions.
//!
//! **JSON** is the faithful dump: nine linked tables, one per table of the
//! model, which is what allows the catalog to be rebuilt or fed to another
//! program.
//!
//! **CSV** is flat by nature, so it cannot hold that graph. It answers another
//! question — "let me sort my library in a spreadsheet" — and for that a single
//! denormalized table beats nine faithful ones. Its values are therefore raw:
//! milliseconds and bytes, not `4:20` and `31.2 MB`, because a column one
//! cannot add up is a column one cannot use.
//!
//! **M3U** is not an export of the catalog but of a *selection*: whatever is on
//! screen, handed to a player.

use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};

pub use aede_core::catalog_export::rows_json;
use aede_core::catalog_export::{album_rows, track_rows};
#[cfg(test)]
use aede_core::catalog_export::{escape, integrity_of};
use aede_core::model::{Catalog, Id};
use aede_core::store;

use super::{Res, data_dir, load};
use crate::args::Args;
use crate::ui;

pub fn export(args: &Args) -> Res {
    // `export` is about the whole catalog and takes no argument. Ignoring one
    // would answer a question that was not asked, with a file that looks right.
    if !args.positionals.is_empty() {
        let name = aede_core::text::shell_arg(&args.positionals.join(" "));
        return Err(format!(
            "export covers the whole catalog and takes no argument.\n\
             To export one album or one artist, ask the command that knows it:\n\
             \taede album --csv -- {name}\n\
             \taede artist --csv -- {name}"
        )
        .into());
    }

    if !args.has("csv") && !args.has("graph") {
        let catalog = super::load_catalog(args, store::load_catalog_only)?;
        return emit(args, &store::to_json(&catalog).to_string_pretty());
    }
    if args.has("graph") {
        if args.has("csv") || args.has("tracks") {
            return Err("--graph is a linked JSON document; drop --csv and --tracks".into());
        }
        let catalog = super::load_catalog(args, store::load_catalog_only)?;
        return export_graph(args, &catalog);
    }
    let catalog = load(args)?;
    if args.has("tracks") {
        let all: Vec<Id> = catalog.tracks.iter().map(|t| t.id).collect();
        tracks_table(&catalog, &all, args)
    } else {
        let all: Vec<Id> = catalog.releases.iter().map(|r| r.id).collect();
        albums_table(&catalog, &all, args)
    }
}

/// Exports the complete local-first graph: derived catalog, attributed source
/// evidence, personal statements, and one materialized edge list joining the
/// three without flattening their provenance.
fn export_graph(args: &Args, catalog: &Catalog) -> Res {
    let root =
        aede_core::catalog_export::graph_document_from_store(&data_dir(args), catalog, None)?;
    emit(args, &root.to_string_pretty())
}

/// Writes the tracks on screen as a table, in whichever format was asked for.
///
/// The counterpart of [`m3u`] for a spreadsheet or a program: same selection,
/// other shape.
pub fn tracks_table(catalog: &Catalog, tracks: &[Id], args: &Args) -> Res {
    let (header, rows) = track_rows(catalog, tracks);
    rows_table(&header, &rows, args)
}

/// Writes to the file given by `--output`, or to standard output.
pub fn emit(args: &Args, text: &str) -> Res {
    preflight_output(args)?;
    match args.value("output") {
        Some(path) => {
            aede_core::atomic_file::write(Path::new(path), text.as_bytes())
                .map_err(|error| format!("{path}: {error}"))?;
            println!(
                "{} {}",
                ui::green("→"),
                format_args!(
                    "written to {} ({})",
                    ui::literal(path),
                    aede_core::text::format_size(text.len() as u64)
                )
            );
        }
        None => {
            let mut stdout = io::stdout().lock();
            stdout
                .write_all(text.as_bytes())
                .and_then(|()| stdout.flush())
                .map_err(|error| format!("cannot write export to standard output: {error}"))?;
        }
    }
    Ok(())
}

/// Checks an explicit export destination before a command changes local data.
///
/// Active stores, writer locks and managed photographs are reserved, including
/// paths reached through directory aliases. Existing audio, final symbolic links
/// and other non-regular outputs are refused. This reads no catalog and creates no files.
pub fn preflight_output(args: &Args) -> Res {
    let Some(raw) = args.value("output") else {
        return Ok(());
    };
    preflight_path(args, Path::new(raw), "export")
}

/// Applies the same file protection to exports and positional backup outputs.
pub(super) fn preflight_path(args: &Args, path: &Path, role: &str) -> Res {
    let raw = path.display();
    if path
        .as_os_str()
        .as_encoded_bytes()
        .last()
        .is_some_and(|&last| std::path::is_separator(char::from(last)))
    {
        return Err(format!("{raw}: {role} destination must name a file").into());
    }
    let subject = if role == "export" {
        "an export"
    } else {
        "a backup"
    };
    if path.components().any(|part| part == Component::ParentDir) {
        // Check the original spelling before metadata can collapse a Windows parent.
        resolved_path(path).map_err(|error| format!("{raw}: {error}"))?;
    }
    let existing = match std::fs::symlink_metadata(path) {
        Ok(metadata) if !metadata.is_file() || metadata.file_type().is_symlink() => {
            return Err(format!(
                "{raw}: refusing a symbolic link or non-regular {role} destination"
            )
            .into());
        }
        Ok(_) => true,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => {
            return Err(format!("{raw}: cannot inspect {role} destination: {error}").into());
        }
    };
    ReservedOutputPaths::new(&data_dir(args))?.check(path, subject)?;
    if existing {
        if aede_core::tags::is_audio_path(path) {
            return Err(format!("{raw}: {subject} cannot replace an audio file").into());
        }
        match aede_core::tags::read(path) {
            Ok(_) | Err(aede_core::tags::TagError::Malformed(_)) => {
                return Err(format!("{raw}: {subject} cannot replace an audio file").into());
            }
            Err(aede_core::tags::TagError::UnrecognizedFormat) => {}
            Err(error) => {
                return Err(format!("{raw}: cannot inspect {role} destination: {error}").into());
            }
        }
    }
    Ok(())
}

/// Catalogue and private state names shared by all explicit CLI output commands.
pub(super) struct ReservedOutputPaths {
    directory: PathBuf,
    files: Vec<PathBuf>,
    photographs: PathBuf,
    eac: PathBuf,
}

impl ReservedOutputPaths {
    pub(super) fn new(data: &Path) -> std::io::Result<Self> {
        let directory = resolved_path(data)?;
        let mut files = Vec::new();
        for name in [
            store::CATALOG_FILE,
            store::sqlite::FILE,
            "catalog.sqlite3-wal",
            "catalog.sqlite3-shm",
            "catalog.sqlite3-journal",
            aede_core::user::USER_FILE,
            aede_core::user::sqlite::FILE,
            "personal.sqlite3-wal",
            "personal.sqlite3-shm",
            "personal.sqlite3-journal",
            aede_core::sources::SOURCES_FILE,
            aede_core::conclusions::CONCLUSIONS_FILE,
            aede_core::accounts::ACCOUNTS_FILE,
            "parental.json",
            "integrity.json",
            ".aede.lock",
            ".aede-server.lock",
            ".integrity-work/.aede.lock",
        ] {
            let path = directory.join(name);
            // A resolvable link reserves its target, including an absent one.
            // A broken link without a resolvable identity still reserves its own name.
            let resolved = if path.symlink_metadata().is_ok_and(|m| m.is_symlink()) {
                aede_core::scan::resolve_path_identity(&path).ok()
            } else {
                Some(resolved_path(&path)?)
            };
            // A malformed store pointing at a directory cannot reserve that
            // other directory's entire tree for ordinary reports.
            if let Some(resolved) = resolved.filter(|target| target != &path && !target.is_dir()) {
                files.push(resolved);
            }
            files.push(path);
        }
        let photographs = directory.join(aede_core::physical::assets::DIRECTORY);
        // Managed photographs never use a symlink as their root.
        let photographs = if photographs.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            photographs.canonicalize().unwrap_or(photographs)
        } else {
            photographs
        };
        let eac = directory.join(aede_core::rip_eac::DIRECTORY);
        let eac = if eac.is_dir() {
            eac.canonicalize()?
        } else {
            eac
        };
        Ok(Self {
            directory,
            files,
            photographs,
            eac,
        })
    }

    /// Skip per-file resolution for copy plans on a separate tree or volume.
    pub(super) fn overlaps(&self, base: &Path) -> bool {
        base.ancestors()
            .any(|ancestor| reserved_alias(ancestor, &self.directory))
            || [&self.directory, &self.photographs, &self.eac]
                .into_iter()
                .chain(&self.files)
                .any(|path| {
                    path.ancestors()
                        .any(|ancestor| reserved_alias(ancestor, base))
                })
    }

    pub(super) fn check(&self, path: &Path, subject: &str) -> Res {
        if let Some(reason) = self.conflict(path)? {
            return Err(format!(
                "{}: {subject} {reason}",
                ui::literal(&path.to_string_lossy())
            )
            .into());
        }
        Ok(())
    }

    /// Identify paths reserved for engine state, whether used as export destinations or companion sources.
    pub(super) fn conflict(&self, path: &Path) -> io::Result<Option<&'static str>> {
        let destination = resolved_path(path)?;
        for component in destination.ancestors() {
            // A future store must stay a filename even when an output has
            // requested a directory under that name.
            if self
                .files
                .iter()
                .any(|file| reserved_alias(component, file))
            {
                return Ok(Some("cannot write to an active Aède store or writer lock"));
            }
            if reserved_alias(component, &self.photographs) {
                return Ok(Some("cannot write into Aède's managed photographs"));
            }
            if reserved_alias(component, &self.eac) {
                return Ok(Some("cannot write into Aède's EAC observation directory"));
            }
            if component
                .parent()
                .is_some_and(|parent| reserved_alias(parent, &self.directory))
                && let Some(name) = component.file_name().and_then(|name| name.to_str())
            {
                let expected = name.to_ascii_lowercase();
                if (store::sqlite::is_migration_backup_name(&expected)
                    || aede_core::user::sqlite::reserved(&expected))
                    && reserved_alias(component, &self.directory.join(expected))
                {
                    return Ok(Some("cannot write to a SQLite migration backup"));
                }
            }
        }
        Ok(None)
    }
}

/// A case variant of a future state path must not become the store itself.
/// Keep platform comparison for existing names and create no probe files.
fn reserved_alias(left: &Path, right: &Path) -> bool {
    if same_path(left, right) {
        return true;
    }
    if !left
        .as_os_str()
        .as_encoded_bytes()
        .eq_ignore_ascii_case(right.as_os_str().as_encoded_bytes())
    {
        return false;
    }
    let (mut left_prefix, mut right_prefix) = (PathBuf::new(), PathBuf::new());
    for (a, b) in left.components().zip(right.components()) {
        left_prefix.push(a.as_os_str());
        right_prefix.push(b.as_os_str());
        if a != b {
            return [&left_prefix, &right_prefix].iter().all(|prefix| {
                std::fs::symlink_metadata(prefix)
                    .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
            });
        }
    }
    false
}

fn same_path(left: &Path, right: &Path) -> bool {
    #[cfg(windows)]
    {
        left.as_os_str()
            .as_encoded_bytes()
            .eq_ignore_ascii_case(right.as_os_str().as_encoded_bytes())
    }
    #[cfg(not(windows))]
    {
        left == right
    }
}

/// Resolves aliases in existing ancestors without creating missing directories.
fn resolved_path(path: &Path) -> std::io::Result<PathBuf> {
    let checked = path
        .components()
        .any(|part| part == Component::ParentDir)
        .then(|| aede_core::scan::resolve_path_identity(path))
        .transpose()?;
    let absolute = std::path::absolute(path)?;
    let mut ancestor = absolute.as_path();
    let mut missing = Vec::new();
    loop {
        match ancestor.canonicalize() {
            Ok(mut resolved) => {
                if !missing.is_empty() && !resolved.is_dir() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::NotADirectory,
                        "export parent is not a directory",
                    ));
                }
                for part in missing.iter().rev() {
                    match part {
                        Component::Normal(name) => resolved.push(name),
                        Component::ParentDir => {
                            resolved.pop();
                        }
                        Component::CurDir => {}
                        _ => {
                            return Err(std::io::Error::new(
                                std::io::ErrorKind::InvalidInput,
                                "invalid export path",
                            ));
                        }
                    }
                }
                if checked.is_some_and(|checked| !same_path(&checked, &resolved)) {
                    return Err(std::io::Error::other(
                        "output path resolves differently after processing its parent components",
                    ));
                }
                return Ok(resolved);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                // A dangling directory link is not a missing directory that
                // this command may create in another tree.
                if std::fs::symlink_metadata(ancestor).is_ok() {
                    return Err(error);
                }
                let Some(part) = ancestor.components().next_back() else {
                    return Err(error);
                };
                let Some(parent) = ancestor.parent() else {
                    return Err(error);
                };
                missing.push(part);
                ancestor = parent;
            }
            Err(error) => return Err(error),
        }
    }
}

/// Field separator, `,` unless asked otherwise.
///
/// Excel in a French or German locale splits on `;` and would show a one-column
/// sheet otherwise. The alternative — a `sep=;` line at the top of the file —
/// is understood by Excel alone and corrupts the file for every other reader.
pub(super) fn separator(args: &Args) -> Result<char, Box<dyn std::error::Error>> {
    match args.value("separator") {
        None => Ok(','),
        Some("tab") => Ok('\t'),
        Some(value) => {
            let mut chars = value.chars();
            match (chars.next(), chars.next()) {
                (Some('"' | '\r' | '\n'), None) => {
                    Err("--separator cannot be a double quote, carriage return or newline".into())
                }
                (Some(c), None) => Ok(c),
                _ => Err(
                    format!("--separator takes one character, or \"tab\": got \"{value}\"").into(),
                ),
            }
        }
    }
}

/// Writes the albums on screen as a table, in whichever format was asked for.
pub fn albums_table(catalog: &Catalog, releases: &[Id], args: &Args) -> Res {
    let (header, rows) = album_rows(catalog, releases);
    rows_table(&header, &rows, args)
}

/// Writes any listing as a table: a header, then the rows as given.
///
/// The listings differ too much to share a shape — a year is not an artist —
/// but they share the quoting, the separator, the JSON typing and where the
/// text ends up. **One function for both formats**, so that an option honoured
/// by one and not the other cannot happen again: `--json` was accepted by every
/// listing and read by none, which printed the ordinary table and dropped the
/// word.
pub fn rows_table(header: &[&str], rows: &[Vec<String>], args: &Args) -> Res {
    // Every listing that can be written out as a table — `album`, `artist`,
    // `facet`, `annotate`'s and `browse`'s own listings among them — ends up
    // here, which makes this the one place `--csv` and `--json` together can
    // be caught for all of them at once, rather than in each caller that
    // happens to offer both.
    if let Some(message) = args.output_conflict(&["csv", "json"]) {
        return Err(message.into());
    }
    if args.has("json") {
        return emit(args, &rows_json(header, rows));
    }
    let separator = separator(args)?;
    let out = aede_core::catalog_export::csv(header, rows, separator);
    emit(args, &out)
}

/// Renders a track list as an extended M3U playlist.
///
/// Paths are absolute, which is what makes the file work wherever it is saved.
/// The rendering itself lives in [`aede_core::playlist`], shared with `aede
/// playlist` — that one writes into the album folder and therefore names its
/// tracks relatively, and two writers agreeing about `#EXTINF` today would
/// disagree about it in six months.
pub fn m3u(catalog: &Catalog, tracks: &[Id]) -> Result<String, String> {
    aede_core::playlist::try_render(catalog, tracks, None, aede_core::playlist::Style::Extended)
}

#[cfg(test)]
#[path = "export_tests.rs"]
mod tests;
