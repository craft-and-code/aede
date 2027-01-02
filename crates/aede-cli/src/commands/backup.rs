//! `aede backup` and `aede restore`: one file out, one file in.
//!
//! Two commands rather than `backup --restore`, and the reason is the one that
//! renamed `artwork` to `extract`: **a command that writes is named for the
//! writing.** Restoring replaces store files and managed photographs — the most destructive
//! thing this program can be asked to do to its own data — and hiding that
//! direction behind an option on a command called *backup* would put the
//! dangerous half under the reassuring name.
//!
//! # What a restore will and will not do
//!
//! It replaces a store the backup holds. It **never deletes** one the backup
//! does not: a backup made before anything was fetched carries no
//! `sources.json`, and treating that as "there should be none" would silently
//! throw away a layer that took twenty minutes of polite requests to build.
//! Left alone, and said out loud — the reader can then decide, which they
//! cannot do about a file that is already gone.
//!
//! Each store is also refused on its own. A backup whose *catalog* this build
//! cannot read still restores the notes, because losing irreplaceable data
//! in order to protect the rebuildable one would be the wrong trade twice over.

#[cfg(test)]
use aede_core::backup::part;
use aede_core::backup::{self, Backup, Part};
use aede_core::{accounts, conclusions, parental, sources, store, user};

use super::Res;
use crate::args::Args;
use crate::ui;

const STORE_FILE_COUNT: usize = 7;

/// Where the file goes, or where it comes from.
///
/// A positional rather than `--output`, because the file is not a detail of
/// this command: it is what the command is about. `aede backup` with nothing
/// after it is refused rather than defaulted — a backup written somewhere the
/// reader did not choose is a backup they will not find.
fn named(args: &Args, form: &str) -> Result<std::path::PathBuf, Box<dyn std::error::Error>> {
    if args.positionals.len() > 1 {
        return Err(format!(
            "one file at a time: {form}; unexpected arguments: {}",
            args.positionals[1..].join(" ")
        )
        .into());
    }
    match args.positionals.first() {
        Some(path) if !path.trim().is_empty() => Ok(std::path::PathBuf::from(path)),
        _ => Err(format!("name the file: {form}").into()),
    }
}

/// `aede backup <file>`: everything Aède knows, in one document.
pub fn backup(args: &Args) -> Res {
    let path = named(args, "aede backup <file>")?;
    let data = super::data_dir(args);
    super::export::preflight_path(args, &path, "backup")?;

    println!("{}", ui::section("Backup"));

    // Overwriting a backup is the one mistake here that cannot be undone by
    // running the command again, so it asks — through the shared prompt, since
    // a second confirmation worded slightly differently is how a reader learns
    // to stop reading them.
    let replace = if path.exists() {
        println!(
            "  {} already exists",
            ui::yellow(&ui::literal(&path.display().to_string()))
        );
        if !super::confirmed(args, "overwrite it")? {
            return Err("nothing was written".into());
        }
        true
    } else {
        args.has("yes")
    };

    // Read straight off the disk rather than through the loaders that refuse a
    // missing catalog: a data folder with notes and no catalog is a perfectly
    // ordinary thing to want backed up.
    let made = aede_core::backup::capture(&data);

    // The same store summary a restore prints, from the same function, so the two
    // commands describe one store in one set of words. Written twice, they
    // would have drifted the first time a field was added to `user.json`.
    for (name, state) in summarise(&made, "nothing here to save") {
        println!("  {name:<18} {}", state.said());
    }

    if made.is_empty() {
        // Writing an empty document and reporting success would teach the
        // reader that the command works — which is precisely the belief that
        // costs them the library later.
        return Err(format!(
            "nothing to back up: {} holds no catalog, conclusions, notes, fetched facts or accounts",
            data.display()
        )
        .into());
    }

    if replace {
        super::export::preflight_path(args, &path, "backup")?;
        backup::write(&made, &path)?;
    } else {
        backup::write_new(&made, &path)?;
    }
    let size = std::fs::metadata(&path)?.len();
    println!(
        "{} {} ({})",
        ui::green("→"),
        ui::literal(&path.display().to_string()),
        aede_core::text::format_size(size)
    );
    println!(
        "  {}",
        ui::dim("aede restore puts it back; nothing here reads or writes your audio")
    );
    Ok(())
}

/// `aede restore <file>`: put a backup back.
pub fn restore(args: &Args) -> Res {
    let path = named(args, "aede restore <file>")?;
    let data = super::data_dir(args);
    let held = backup::read(&path)?;

    println!("{}", ui::section("Restore"));
    println!(
        "  made {} by Aède {}",
        ui::since(held.made_at),
        ui::literal(match held.made_by.is_empty() {
            true => "of an unknown version",
            false => &held.made_by,
        })
    );
    println!(
        "  into {}",
        ui::dim(&ui::literal(&data.display().to_string()))
    );

    // Said before the question is asked, not after it is answered: a reader
    // agreeing to "replace files" has agreed to nothing they can picture.
    let into = restore_paths(&held, &data)?;
    preflight_restore(&held, &path, &data, &into)?;
    let mut writing = 0usize;
    // Photographs are several managed files, not a single store destination.
    let [photographs, store_parts @ ..] = summarise(&held, "not in this backup");
    let parts = std::iter::once((photographs, None))
        .chain(store_parts.into_iter().zip(into.iter().map(Some)));
    for ((name, state), path) in parts {
        match state {
            Doing::Write(what) => {
                writing += 1;
                let here = match path {
                    Some(path) if path.exists() => "replaces what is there",
                    Some(_) => "nothing there yet",
                    None => "managed photograph files",
                };
                let destination = path
                    .map(|path| format!(" at {}", ui::literal(&path.display().to_string())))
                    .unwrap_or_default();
                println!(
                    "  {name:<18} {what} — {}",
                    ui::dim(&format!("{here}{destination}"))
                );
            }
            // Nothing is written, so nothing is lost: the file on disk stays as
            // it is whether the backup is silent about it or holds something
            // this build refuses.
            Doing::Skip(why) => println!(
                "  {name:<18} {}",
                ui::dim(&format!("{why} — left as it is"))
            ),
        }
    }
    if writing == 0 {
        return Err("nothing in this backup can be restored by this build".into());
    }
    println!(
        "  {}",
        ui::dim("a store this backup does not hold is left exactly as it is, never deleted")
    );

    if !super::confirmed(args, "restore it")? {
        return Err("nothing was restored".into());
    }

    aede_core::backup::restore_to(&held, &data)?;
    println!(
        "{} {} restored",
        ui::green("→"),
        ui::plural(writing, "store")
    );
    if let Some(catalog) = held.catalog.held() {
        catch_up(catalog);
    }
    println!("  {}", ui::dim("your audio was not touched"));
    Ok(())
}

fn restore_paths(
    held: &Backup,
    data: &std::path::Path,
) -> Result<[std::path::PathBuf; STORE_FILE_COUNT], store::StoreError> {
    let personal = if held.user.held().is_some() {
        user::sqlite::active_path(data)?
    } else {
        user::user_path(data)
    };
    Ok([
        store::catalog_path(data),
        conclusions::conclusions_path(data),
        personal,
        sources::sources_path(data),
        accounts::accounts_path(data),
        parental::path(data),
        aede_core::integrity_store::path(data),
    ])
}

/// Rejects known-invalid destinations before any store can be replaced.
/// Each subsequent save is atomic on its own, but an unexpected later I/O
/// failure can still leave a partial restore across the separate files.
fn preflight_restore(
    held: &Backup,
    archive: &std::path::Path,
    data: &std::path::Path,
    into: &[std::path::PathBuf; STORE_FILE_COUNT],
) -> Res {
    backup::preflight(held, data)?;
    let archive = archive.canonicalize()?;
    let writing: [_; STORE_FILE_COUNT] = [
        held.catalog.held().is_some(),
        held.conclusions.held().is_some(),
        held.user.held().is_some(),
        held.sources.held().is_some(),
        held.accounts.held().is_some(),
        held.parental.held().is_some(),
        held.integrity.held().is_some(),
    ];
    for (path, write) in into.iter().zip(writing) {
        if !write {
            continue;
        }
        if path
            .canonicalize()
            .is_ok_and(|destination| destination == archive)
        {
            return Err(format!("{}: restoring would overwrite its input backup; move the archive outside the store destinations", path.display()).into());
        }
    }
    Ok(())
}

/// Says that a restored catalog is a photograph, and what to do about it.
///
/// **A restore does not put the library back; it puts back what the library
/// looked like.** The first version said "aede scan checks the library against
/// it", which is both vague and half the truth: a scan does not check, it
/// reconciles, and it reconciles in *both* directions — files added since are
/// read in, files gone since are dropped. A reader told only that something is
/// "checked" has no reason to run it, and will go on browsing a catalog that
/// lists records they deleted a month ago.
///
/// The date makes it concrete. "Run a scan" is advice nobody weighs; "this
/// describes your library as it was twelve days ago" is a fact they can weigh
/// against what they have been doing for twelve days.
fn catch_up(catalog: &aede_core::model::Catalog) {
    println!(
        "  {}",
        ui::dim(&format!(
            "this catalog was scanned {} and describes the library as it was then",
            ui::since(catalog.scanned_at)
        ))
    );
    println!(
        "  {}",
        ui::dim(
            "aede scan brings it up to date: files added since are read in, files gone since are dropped"
        )
    );

    // The case this command exists for is a disk that failed, and the machine
    // that reads the backup is often not the machine that wrote it. A watched
    // folder that is not here is not an error — the drive may simply not be
    // mounted yet. Scans retain temporarily unavailable roots, but cannot bring
    // their entries up to date until the original folder is reachable again.
    let unavailable: Vec<&String> = catalog
        .roots
        .iter()
        .filter(|root| !std::path::Path::new(root).is_dir())
        .collect();
    if unavailable.is_empty() {
        return;
    }
    println!(
        "  {} {} available on this machine:",
        ui::yellow("!"),
        match unavailable.len() {
            1 => "one watched folder is not".to_string(),
            n => format!("{n} watched folders are not"),
        }
    );
    for root in &unavailable {
        println!("      {}", ui::literal(root));
    }
    println!(
        "  {}",
        ui::dim(
            "a scan now retains unavailable roots without refreshing them — make them available as folders first, or \
             aede roots --remove says you meant to let it go"
        )
    );
}

/// What a command is about to do with one store, and what it holds.
enum Doing {
    /// It goes in, or comes out. Carries what it amounts to, in a few words.
    Write(String),
    /// It does not, and why. Nothing on disk changes either way.
    Skip(String),
}

impl Doing {
    /// One line for a reader, whichever it is.
    fn said(&self) -> String {
        match self {
            Doing::Write(what) => what.clone(),
            Doing::Skip(why) => ui::dim(why),
        }
    }
}

/// The store files and managed photographs, named in a fixed order.
///
/// **One function for both commands.** `backup` and `restore` talk about the
/// same parts, and two lists of wording would have drifted the first
/// time a field was added to one of them — the same reason the role vocabulary
/// is one table read in both directions. Only the words for "there is none"
/// differ, because they mean different things on the way out and on the way in,
/// so that one is passed in.
fn summarise(held: &Backup, nothing: &str) -> [(&'static str, Doing); STORE_FILE_COUNT + 1] {
    [
        (
            "physical photographs",
            state(
                &held.physical_photos,
                |rows| ui::plural(rows.len(), "photograph"),
                nothing,
            ),
        ),
        ("catalog", state(&held.catalog, catalog_of, nothing)),
        (
            "conclusions",
            state(&held.conclusions, conclusions_of, nothing),
        ),
        ("what you said", state(&held.user, user_of, nothing)),
        (
            "what sources said",
            state(&held.sources, sources_of, nothing),
        ),
        (
            "accounts",
            state(
                &held.accounts,
                |accounts| ui::plural(accounts.all().len(), "account"),
                nothing,
            ),
        ),
        (
            "parental controls",
            state(
                &held.parental,
                |_| "policies and listening usage".into(),
                nothing,
            ),
        ),
        (
            "integrity references",
            state(
                &held.integrity,
                |value| match aede_core::integrity_store::from_json(value) {
                    Ok(store) => format!(
                        "{} tracked files, {} rip reference sets",
                        store.files.len(),
                        store.rip_references.len()
                    ),
                    Err(_) => "unreadable references".into(),
                },
                nothing,
            ),
        ),
    ]
}

/// One store: what it holds, or why there is nothing to do with it.
fn state<T>(part: &Part<T>, of: impl Fn(&T) -> String, nothing: &str) -> Doing {
    match part {
        Part::Held(store) => Doing::Write(of(store)),
        Part::Empty => Doing::Skip(nothing.to_string()),
        // Never silent. A store that will not read is the one thing here that
        // somebody must be told about now rather than discover at the moment
        // they most need the file.
        Part::Unreadable(why) => Doing::Skip(format!("{} {}", ui::red("×"), ui::literal(why))),
    }
}

fn catalog_of(catalog: &aede_core::model::Catalog) -> String {
    format!(
        "{}, {}",
        ui::plural(catalog.tracks.len(), "track"),
        ui::plural(catalog.releases.len(), "album")
    )
}

fn conclusions_of(gathered: &conclusions::Conclusions) -> String {
    format!(
        "{}, {}",
        ui::plural(gathered.files.len(), "file result"),
        ui::plural(gathered.analyses.len(), "analysis")
    )
}

/// What is in `user.json`, counting only what is in it.
///
/// The zeros are left out: "2 annotations, 0 collection, 0 record set aside"
/// spends two thirds of a line saying nothing, and a reader checking that their
/// notes are in the file has to find the one number that is not a zero. A store
/// holding none of these does not exist on disk in the first place, so there
/// is always something to say.
fn user_of(data: &aede_core::user::UserData) -> String {
    let counts = [
        (data.annotations.len(), "annotation"),
        (data.relation_annotations.len(), "relation annotation"),
        (data.client_preferences.len(), "client preference"),
        (data.collections.len(), "collection"),
        (data.set_aside.len(), "record set aside"),
        (data.same_artist.len(), "artist filing rule"),
        (data.disc_names.len(), "named disc track"),
        (data.split_films.len(), "divided film"),
        (data.plays.len(), "play"),
        (data.counts.len(), "play counter"),
        (data.playlists.len(), "playlist"),
        (data.scrobbles.len(), "client listen"),
        (data.playback_states.len(), "playback profile"),
        (data.track_identities.len(), "track identity"),
        (data.relinks.len(), "reattachment decision"),
    ];
    let said: Vec<String> = counts
        .iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, what)| ui::plural(*count, what))
        .collect();
    match said.is_empty() {
        true => "nothing written yet".to_string(),
        false => said.join(", "),
    }
}

fn sources_of(layer: &aede_core::sources::Sources) -> String {
    ui::plural(layer.records.len(), "record")
}

#[cfg(test)]
#[path = "backup_tests.rs"]
mod tests;
