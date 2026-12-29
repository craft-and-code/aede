//! Scanning folders and managing the watched folder list.

use std::collections::HashMap;
use std::error::Error;
use std::path::{Path, PathBuf};

use aede_core::model::Catalog;
use aede_core::scan::{self, Progress, ScanOptions};
use aede_core::stats;
use aede_core::store;
use aede_core::text;

use super::{Res, data_dir, load};
use crate::args::Args;
use crate::ui::{self, Align, Table};

#[path = "scan_report.rs"]
mod report_output;
#[path = "scan_root_identity.rs"]
mod root_identity;

pub fn scan(args: &Args) -> Res {
    run_scan(args, Watched::AndWhateverWasNamed, &mut |_| {})
}

/// Runs the watched-root scan and forwards its real traversal/read progress.
pub fn rescan_with_progress(args: &Args, progress: &mut (dyn FnMut(Progress) + Send)) -> Res {
    run_scan(args, Watched::Only, progress)
}

/// Where the roots of a run come from.
#[derive(PartialEq)]
enum Watched {
    /// A user typing `aede scan <folder>` is also asking for it to be watched.
    AndWhateverWasNamed,
    /// A scan nobody typed: the catalog's own list, and nothing else.
    Only,
}

fn run_scan(args: &Args, watched: Watched, on_progress: &mut (dyn FnMut(Progress) + Send)) -> Res {
    let catalog_file = store::catalog_path(&data_dir(args));

    // A catalog from an earlier version must not block the scan: we start over
    // and say so.
    let stored = match store::load(&catalog_file) {
        Ok(value) => value,
        Err(store::StoreError::Version { found, expected }) if found < expected => {
            eprintln!(
                "{}",
                ui::yellow("Catalog from an earlier version: full scan.")
            );
            None
        }
        Err(store::StoreError::Version { found, expected }) if found > expected => {
            return Err(format!(
                "catalog version {found} is newer than supported version {expected}; use a compatible Aède release"
            ).into());
        }
        Err(e) => return Err(e.into()),
    };
    scan_from(args, watched, stored.as_ref(), on_progress)
}

fn scan_from(
    args: &Args,
    watched: Watched,
    previous: Option<&Catalog>,
    on_progress: &mut (dyn FnMut(Progress) + Send),
) -> Res {
    let dir = data_dir(args);
    let catalog_file = store::catalog_path(&dir);
    let unavailable_roots = unavailable_roots()?
        .into_iter()
        .map(|raw| root_identity::resolve(&raw).map(|identity| (raw, identity)))
        .collect::<Result<Vec<_>, _>>()?;
    let roots = match watched {
        Watched::AndWhateverWasNamed => resolve_roots(args, previous, &unavailable_roots)?,
        Watched::Only => previous
            .map(|c| c.roots.iter().map(PathBuf::from).collect())
            .unwrap_or_default(),
    };
    root_identity::validate_selection(previous, &roots, &unavailable_roots)?;

    let (disc_names, split_films) = super::merge::disc_choices(&dir)?;
    let options = ScanOptions {
        force_read: args.has("full"),
        threads: args.number_or("threads", 0)?,
        follow_symlinks: args.has("follow-symlinks"),
        skip_hidden: !args.has("include-hidden"),
        // Read from the catalog rather than from this command line: a plain
        // `aede scan` re-reads every root, and an exclusion that had to be
        // retyped would be forgotten exactly when it mattered.
        excluded: previous
            .map(|c| c.excluded.iter().map(PathBuf::from).collect())
            .unwrap_or_default(),
        // The preview and publication both use the owner's saved artist filing rules.
        same_artist: super::merge::stated(&dir)?,
        disc_names,
        split_films,
        unavailable_roots: unavailable_roots
            .iter()
            .flat_map(|(declared, identity)| [declared.clone(), identity.clone()])
            .collect(),
    };

    let machine = args.has("json");
    if !machine {
        println!(
            "{}",
            ui::bold(if args.has("dry-run") {
                "Previewing scan…"
            } else {
                "Scanning folders…"
            })
        );
    }
    let (mut catalog, mut report) = scan::scan(&roots, previous, &options, |progress| {
        on_progress(progress);
        if machine {
            return;
        }
        match progress {
            Progress::Discovered(count) => {
                println!("  {count} audio files spotted");
            }
            Progress::Read { done, total } => {
                if total > 0 {
                    print!("\r  reading: {done}/{total}   ");
                    use std::io::Write;
                    let _ = std::io::stdout().flush();
                }
            }
        }
    })?;
    root_identity::validate_result(previous, &catalog, &unavailable_roots, &options.excluded)?;
    if report.read > 0 && !machine {
        println!();
    }

    // Freshly read files have no inherited verdicts. The independent store
    // can reattach results when the complete file identity still matches.
    if options.force_read || previous.is_none() || report.read > 0 {
        let conclusions_file = aede_core::conclusions::conclusions_path(&dir);
        let gathered = aede_core::conclusions::load(&conclusions_file)?.or_else(|| {
            // Reading a legacy catalog is pure. A full scan must carry its
            // embedded conclusions until the protected save migrates them.
            previous.map(aede_core::conclusions::Conclusions::from_catalog)
        });
        if let Some(mut gathered) = gathered {
            // A reread may have rejected a prefix fingerprint after correcting
            // programme facts. Byte identity alone must not resurrect it here.
            let previous_fingerprints: HashMap<_, _> = previous
                .into_iter()
                .flat_map(|catalog| &catalog.files)
                .filter(|file| file.fingerprint.is_some())
                .map(|file| (file.path.as_str(), file))
                .collect();
            for file in &catalog.files {
                if let Some(old) = previous_fingerprints.get(file.path.as_str())
                    && !scan::same_programme_durations(
                        old,
                        file.properties.duration_ms,
                        file.data_image.as_ref(),
                    )
                    && let Some(record) = gathered.files.get_mut(&file.path)
                {
                    record.fingerprint = None;
                }
            }
            // With a previous catalog the core already carried all retained
            // analyses through report import and reconciliation. Restore that
            // complete snapshot after attaching native conclusions; replaying
            // it into the old store would recreate resolved waiting paths.
            let fresh_analyses = std::mem::take(&mut catalog.analyses);
            gathered.attach(&mut catalog);
            if previous.is_some() {
                catalog.analyses = fresh_analyses;
            } else {
                // A rebuilt catalog has not seen the independent store yet.
                // Fresh sidecar reports still keep the normal date priority.
                aede_core::analysis::merge_into(
                    &mut catalog,
                    fresh_analyses,
                    aede_core::clock::now_seconds(),
                );
                report.attached += aede_core::analysis::reconcile(&mut catalog);
            }
        }
    }
    report.analyses = catalog.analyses.len();
    if args.has("dry-run") {
        report_output::print(&report, &catalog, &catalog_file, true, machine);
        return Ok(());
    }

    // Persist evidence before replacing the graph. If the final reconciliation
    // cannot be saved, old references still carry enough evidence to recover
    // safely on the next read rather than guessing from a filename.
    let user_file = aede_core::user::user_path(&dir);
    let mut personal = aede_core::user::load(&user_file)?;
    if let (Some(data), Some(previous)) = (&mut personal, previous) {
        let before = aede_core::user::to_json(data);
        aede_core::user::reconcile(data, previous);
        if aede_core::user::to_json(data) != before {
            aede_core::user::save(data, &user_file)?;
        }
    }
    store::save(&catalog, &catalog_file)?;
    if let Some(data) = &mut personal {
        let before = aede_core::user::to_json(data);
        aede_core::user::reconcile(data, &catalog);
        if aede_core::user::to_json(data) != before {
            aede_core::user::save(data, &user_file)?;
        }
    }
    report_output::print(&report, &catalog, &catalog_file, false, machine);
    Ok(())
}

#[cfg(test)]
#[path = "scan_tests.rs"]
mod tests;

/// Works out which folders to walk.
///
/// The watched folders accumulate across runs. Scanning a second library must
/// add to the catalog, not silently replace it — that mistake costs the user
/// their whole catalog with no warning. `--replace` asks for the old
/// behaviour explicitly.
fn resolve_roots(
    args: &Args,
    stored: Option<&Catalog>,
    unavailable: &[(PathBuf, PathBuf)],
) -> Result<Vec<PathBuf>, Box<dyn Error>> {
    if args.has("replace") && args.positionals.is_empty() {
        return Err("--replace requires at least one named folder".into());
    }
    let mut roots: Vec<PathBuf> = Vec::new();

    if !args.has("replace")
        && let Some(catalog) = stored
    {
        for root in &catalog.roots {
            let path = PathBuf::from(root);
            // A saved root may be temporarily unmounted. Let the core report
            // its failure and preserve its entries while other roots advance.
            roots.push(path);
        }
    }

    for raw in &args.positionals {
        let path = PathBuf::from(raw);
        // An owned job may explicitly retain a root the host cannot expose.
        // The declaration grants no permission to other missing paths.
        let declared = unavailable.iter().find(|(raw, _)| raw == &path);
        let identity = match declared {
            Some((_, identity)) => identity.clone(),
            None => {
                let identity = root_identity::resolve(&path)?;
                if !identity.is_dir() {
                    return Err(format!("\"{raw}\" is not a readable folder").into());
                }
                identity
            }
        };
        roots.push(identity);
    }

    if roots.is_empty() {
        // An empty list is legitimate once a catalog exists: it means the last
        // watched folder was dropped, and this scan is what empties the
        // catalog — exactly what `roots --remove` said to run. Refusing here
        // would leave those files in the catalog with no way out.
        if stored.is_none() {
            return Err("give at least one folder: aede scan ~/Music".into());
        }
        eprintln!(
            "{}",
            ui::yellow("No folder is watched any more: the catalog will be emptied.")
        );
    }

    Ok(dedupe_roots(roots, unavailable))
}

/// Removes duplicates and roots covered by an ordinary parent traversal.
/// Explicit roots must survive adding a parent that would skip their path or
/// cannot currently reach them.
fn dedupe_roots(mut roots: Vec<PathBuf>, unavailable: &[(PathBuf, PathBuf)]) -> Vec<PathBuf> {
    let mut walkable = HashMap::new();
    let mut covers = |parent: &Path, child: &Path| {
        // An empty mountpoint is not proof that the parent can scan the volume.
        if unavailable
            .iter()
            .any(|(raw, identity)| child.starts_with(raw) || child.starts_with(identity))
        {
            return false;
        }
        child.strip_prefix(parent).is_ok_and(|suffix| {
            !suffix.components().any(|part| {
                matches!(part, std::path::Component::Normal(name) if name.to_string_lossy().starts_with('.'))
            }) && child
                .ancestors()
                .take_while(|ancestor| ancestor.starts_with(parent))
                .all(|ancestor| {
                    let is_explicit_root = ancestor == parent;
                    *walkable
                        .entry((ancestor.to_path_buf(), is_explicit_root))
                        .or_insert_with(|| {
                            (is_explicit_root
                                || ancestor.symlink_metadata().is_ok_and(|meta| meta.is_dir()))
                                && ancestor.read_dir().is_ok()
                        })
                })
        })
    };
    roots.sort();
    roots.dedup();
    let mut kept: Vec<PathBuf> = Vec::new();
    for root in roots {
        if kept.iter().any(|parent| covers(parent, &root)) {
            continue;
        }
        kept.retain(|child| !covers(&root, child));
        kept.push(root);
    }
    kept
}

/// Publish the edited policy with the scan that applies it, or save just the
/// policy when the user explicitly defers the scan.
fn take_effect(args: &Args, catalog: &Catalog, message: &str, pending: &str) -> Res {
    if args.has("no-scan") {
        store::save_catalog_preserving_conclusions(catalog, &store::catalog_path(&data_dir(args)))?;
        println!("{message}");
        println!("{}", ui::dim(&format!("  {pending}")));
        println!("{}", ui::dim("  run `aede scan` when you want it applied"));
        return Ok(());
    }
    println!("{}", ui::dim("  rescanning so that it takes effect…"));
    // The positional in `roots --remove` must not become a new watched root.
    scan_from(args, Watched::Only, Some(catalog), &mut |_| {})?;
    println!("{message}");
    Ok(())
}

pub fn roots(args: &Args) -> Res {
    let exclusion = args.value("exclude");
    let remove = args.has("remove");
    let deferred = args.has("no-scan");
    if exclusion == Some("") {
        return Err("--exclude requires a nonempty path".into());
    }
    if deferred && exclusion.is_none() && !remove {
        return Err("--no-scan requires --remove or --exclude".into());
    }
    let removal = if remove && exclusion.is_none() {
        if let [target] = args.positionals.as_slice()
            && !target.is_empty()
        {
            Some(target.as_str())
        } else {
            return Err("--remove requires exactly one folder: aede roots --remove ~/Music".into());
        }
    } else {
        if !args.positionals.is_empty() {
            return Err(if exclusion.is_some() {
                "--exclude takes one path as its value, with no positional arguments"
            } else {
                "roots takes no path when listing; use aede scan FOLDER to add a watched folder"
            }
            .into());
        }
        None
    };
    let dir = data_dir(args);
    let catalog_file = store::catalog_path(&dir);
    let mut catalog = if deferred || (exclusion.is_none() && !remove) {
        super::load_catalog(args, store::load_catalog_only)?
    } else {
        load(args)?
    };

    // Exclusions live here rather than in a command of their own: what is
    // watched and what is deliberately not watched are one question, and a
    // user asking "what does Aède look at" should get one screen.
    if let Some(folder) = exclusion {
        let removable = if remove {
            catalog.excluded.as_slice()
        } else {
            &[]
        };
        let wanted = super::path_key(&root_identity::resolve_change(folder, removable)?)?;
        if remove {
            let before = catalog.excluded.len();
            catalog.excluded.retain(|f| f != &wanted);
            if catalog.excluded.len() == before {
                return Err(format!("\"{folder}\" is not excluded").into());
            }
            if let Some(parent) = catalog
                .excluded
                .iter()
                .find(|parent| text::is_under(&wanted, parent))
            {
                return take_effect(
                    args,
                    &catalog,
                    &format!(
                        "{} removed the rule for {}; it remains excluded by {}",
                        ui::green("->"),
                        ui::literal(folder),
                        ui::literal(parent)
                    ),
                    "the enclosing exclusion still applies",
                );
            }
            return take_effect(
                args,
                &catalog,
                &format!(
                    "{} {} will be read again",
                    ui::green("->"),
                    ui::literal(folder)
                ),
                "it will be read again at the next scan",
            );
        }
        if catalog.excluded.contains(&wanted) {
            return Err(format!("\"{folder}\" is already excluded").into());
        }
        catalog.excluded.push(wanted);
        catalog.excluded.sort();
        return take_effect(
            args,
            &catalog,
            &format!(
                "{} {} will not be read",
                ui::green("->"),
                ui::literal(folder)
            ),
            "its files stay in the catalog until the next scan",
        );
    }

    // `--remove` is a flag, and the folder is the argument. It used to take
    // its value, which made one option mean two things — a flag on `love`, a
    // value here — and an option with two meanings is one nobody can predict.
    if let Some(target) = removal {
        let wanted = super::path_key(&root_identity::resolve_change(target, &catalog.roots)?)?;
        let before = catalog.roots.len();
        catalog.roots.retain(|r| r != &wanted);
        if catalog.roots.len() == before {
            return Err(format!("\"{target}\" is not a watched folder").into());
        }
        take_effect(
            args,
            &catalog,
            &format!(
                "{} no longer watching {}",
                ui::green("->"),
                ui::literal(target)
            ),
            "its files stay in the catalog until the next scan",
        )?;
        if catalog.roots.is_empty() && !deferred {
            println!(
                "{}",
                ui::yellow("  no folder is watched any more: the catalog is empty")
            );
        }
        return Ok(());
    }

    println!("{}", ui::section("Watched folders"));
    // The same three measures every listing and every page carries. A folder
    // count without a weight is the one figure a user cannot act on: knowing a
    // drive holds four thousand tracks says nothing about whether it will fit
    // anywhere.
    let mut t = Table::new(&["Folder", "Tracks", "Duration", "Size"])
        .align(1, Align::Right)
        .align(2, Align::Right)
        .align(3, Align::Right)
        .path_limit(0, 60);
    for root in &catalog.roots {
        let total = stats::root_totals(&catalog, Some(root));
        t.push(vec![
            ui::literal(root),
            total.tracks.to_string(),
            text::format_duration(total.duration_ms),
            text::format_size(total.bytes),
        ]);
    }

    // Files left over from a folder that was dropped and not yet rescanned.
    // The removal message promises they are still there; a table that does not
    // show them makes that promise unverifiable.
    let orphans = stats::root_totals(&catalog, None);
    if orphans.files > 0 {
        t.push(vec![
            "(no longer watched)".into(),
            orphans.tracks.to_string(),
            text::format_duration(orphans.duration_ms),
            text::format_size(orphans.bytes),
        ]);
    }
    print!("{}", t.render());

    if catalog.roots.len() + usize::from(orphans.files > 0) > 1 {
        println!(
            "  {}",
            ui::dim(&format!(
                "{} · {} · {} in all",
                ui::plural(catalog.tracks.len(), "track"),
                ui::long_duration(catalog.total_duration_ms()),
                text::format_size(catalog.total_size())
            ))
        );
    }
    if orphans.files > 0 {
        println!(
            "  {}",
            ui::dim("run `aede scan` to drop what is no longer watched")
        );
    }

    // Shown on the same screen as the roots, because "what does Aède read" is
    // one question and an exclusion nobody can see is one nobody remembers
    // setting — which is how a folder goes missing from a library for months.
    if !catalog.excluded.is_empty() {
        println!("{}", ui::section("Never read"));
        let mut t = Table::new(&["Folder"]).path_limit(0, 70);
        for folder in &catalog.excluded {
            t.push(vec![ui::literal(folder)]);
        }
        print!("{}", t.render());
        println!(
            "  {}",
            ui::dim("aede roots --exclude <folder> --remove reads it again")
        );
    }
    // Where the answers themselves are kept. `roots` is the command someone
    // runs to ask where their things are, and the catalog file was the one
    // location it never named — only `scan` mentioned it, once, in passing.
    println!(
        "  {}",
        ui::dim(&format!(
            "catalog: {}",
            ui::literal(&catalog_file.display().to_string())
        ))
    );
    Ok(())
}

fn unavailable_roots() -> Result<Vec<PathBuf>, String> {
    if std::env::var("AEDE_DELEGATED_CHILD").as_deref() != Ok("1")
        || !std::env::var_os("AEDE_DELEGATED_DATA_DIR")
            .is_some_and(|path| Path::new(&path).is_absolute())
    {
        return Ok(Vec::new());
    }
    let input = match std::env::var("AEDE_UNAVAILABLE_ROOTS") {
        Ok(input) => input,
        Err(std::env::VarError::NotPresent) => return Ok(Vec::new()),
        Err(std::env::VarError::NotUnicode(_)) => return Err("invalid unavailable roots".into()),
    };
    let value = aede_core::json::parse(&input).map_err(|_| "invalid unavailable roots")?;
    let aede_core::json::Json::Arr(rows) = value else {
        return Err("invalid unavailable roots".into());
    };
    if rows.len() > 64 {
        return Err("invalid unavailable roots".into());
    }
    rows.iter()
        .map(|row| {
            row.as_str()
                .filter(|path| {
                    path.len() <= 4096 && !path.contains('\0') && Path::new(path).is_absolute()
                })
                .map(PathBuf::from)
                .ok_or_else(|| "invalid unavailable root".into())
        })
        .collect()
}
