//! Command implementations.
//!
//! One module per group of related commands. Everything they share — where the
//! catalog lives, how it is loaded, how a role is spelled out — stays here.

mod accounts;
mod album;
mod analyze;
mod annotate;
mod artist;
mod artwork;
mod backup;
mod browse;
mod cancel;
mod check;
mod copy;
mod covers;
mod credit;
mod credits;
mod devices;
mod discography;
mod discogs;
mod doctor;
mod export;
mod facet;
mod fetch;
#[cfg(test)]
mod fetch_test_capture;
mod fingerprint;
mod identify;
mod import;
mod inspect;
mod integrity;
mod labels;
mod logos;
mod lyrics;
mod merge;
mod navigation;
mod play;
mod playlist;
mod portraits;
mod presets;
mod recording;
mod relation;
mod release_group;
mod releases;
mod reset;
mod review;
mod rules;
mod scan;
mod search;
mod secret_output;
mod serve;
mod sourced_artist;
mod sources;
mod spectrum;
mod stats;
mod summaries;
#[cfg(unix)]
mod terminal_mode;
mod track;
#[cfg(any(windows, test))]
mod windows_console;
mod work;

pub use accounts::accounts;
pub use album::show_album;
pub use analyze::analyze;
use annotate::panel_for;
pub use annotate::{
    collection, collections, favourites, history, love, note, notes, played, query, rate, tag,
};
pub use artist::show_artist;
pub use artwork::artwork;
pub use backup::{backup, restore};
pub use browse::{list_albums, list_artists, list_countries, list_genres, list_labels, list_years};
pub use cancel::cancel;
pub use check::check;
pub use copy::copy;
pub use credit::credit;
pub use credits::show_credits;
pub use devices::{cast, devices};
pub use discography::missing;
pub use doctor::show_doctor;
pub use export::{export, preflight_output};
pub use facet::{show_genre, show_label};
pub use fetch::fetch;
pub use fingerprint::fingerprint;
pub use import::import;
pub use inspect::inspect;
pub use integrity::integrity;
pub use merge::merge;
pub use play::play;
pub use playlist::playlist;
pub use presets::presets;
pub use recording::show_recording;
pub(crate) use relation::edits_relation;
pub use relation::{relation, relations};
pub use release_group::show_release_group;
pub use reset::reset;
pub use review::review;
pub use rules::rules;
pub use scan::{roots, scan};
pub use search::search;
pub use serve::serve;
pub use sources::{panel_for as sources_panel_for, sources};
pub use spectrum::spectrum;
pub use stats::show_stats;
pub use track::show_track;
pub use work::show_work;

use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::path::{Path, PathBuf};

use aede_core::model::{Catalog, EntityKind, Id, Release};
use aede_core::query;
use aede_core::sources as core_sources;
use aede_core::store;
use aede_core::tags::AudioProperties;
use aede_core::text;

use crate::args::{Args, Window};
use crate::ui::{self, Table};

/// What every command returns: nothing useful, or an error already worded for
/// the user.
pub type Res = Result<(), Box<dyn Error>>;

fn ensure_query_values(parsed: &query::Query, context: &query::Context<'_>) -> Res {
    if let Some((what, value)) = query::unknown_values(parsed, context).first() {
        return Err(
            format!("no {what} matches \"{value}\".\nRun \"aede {what}s\" for the list.").into(),
        );
    }
    Ok(())
}

fn quoted_query_value(value: &str) -> String {
    if value.starts_with('=')
        || value.contains(|ch: char| ch.is_whitespace() || matches!(ch, '\'' | '"' | '(' | ')'))
    {
        // The grammar accepts adjacent quoted runs. Quote a literal double
        // quote with single quotes, rather than discarding it or introducing
        // an escaping convention the query tokenizer does not understand.
        format!("\"{}\"", value.replace('"', "\"'\"'\""))
    } else {
        value.to_string()
    }
}

/// Asks before something irreversible, unless `--yes` was given.
///
/// With no terminal to ask on — a script, a pipe — it refuses rather than
/// assuming an answer. Assuming "no" would make a scripted run fail silently;
/// assuming "yes" would destroy something nobody agreed to lose.
///
/// `what` completes both the question and the refusal, so a message names the
/// act rather than talking about "the operation". Shared rather than copied:
/// it lived in `reset` alone until `history --remove` needed the same
/// question, and a second confirmation prompt worded slightly differently is
/// how a user learns to stop reading them.
pub fn confirmed(args: &Args, what: &str) -> Result<bool, Box<dyn Error>> {
    use std::io::{IsTerminal, Write};
    if args.has("yes") {
        return Ok(true);
    }
    let delegated_terminal = std::env::var_os("AEDE_DELEGATED_CHILD").is_some()
        && std::env::var_os("AEDE_DELEGATED_STDIN_TTY").is_some();
    if !std::io::stdin().is_terminal() && !delegated_terminal {
        return Err(format!("no terminal to confirm on: add --yes to {what}").into());
    }
    print!("  Type \"yes\" to confirm: ");
    std::io::stdout().flush()?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    Ok(answer.trim().eq_ignore_ascii_case("yes"))
}

/// A folder the user named, resolved the way the catalog stores folders.
///
/// **Every path that arrives from the command line and will be compared against
/// a stored one goes through here.** The catalog keeps its watched roots
/// canonical, and the comparisons that matter — is this file under that root,
/// is this destination inside my library — are string comparisons on a
/// separator boundary ([`aede_core::text::is_under`]). A path reached through a
/// symbolic link names the same folder by a string that never compares equal,
/// so the answer comes back "no" for a folder that plainly is.
///
/// On macOS this is not a corner case but the ordinary one: `/var` is a link to
/// `/private/var` and `/tmp` to `/private/tmp`, so most paths exist in two
/// spellings and only one of them is ever the catalog's.
///
/// The step was written out four times, slightly differently, in `scan`,
/// `roots`, `check` and `copy` — and `copy`, the one command that *writes*, was
/// the one that had left it out. Its "this destination is inside your library"
/// refusal therefore waved through precisely the case it exists to catch. One
/// helper, so that the fifth command cannot forget it.
///
/// A path the filesystem will not resolve comes back as it was: acting on the
/// name given is better than refusing outright.
pub fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Converts a resolved path to a catalog key without changing native spelling.
///
/// A symlink's target need not be UTF-8 even when its command-line name is.
/// Refusing it avoids comparing or saving the key of a different path.
fn path_key(path: &Path) -> Result<String, Box<dyn Error>> {
    path.to_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("{path:?}: path cannot be represented as UTF-8").into())
}

/// Catalogue spellings for the folders or files restricting a run.
/// An empty scope selects the whole catalogue.
///
/// Shared by every command that takes `[folder…]` and acts on the files under
/// it — `check`, `spectrum`, `playlist`, `extract`, `fingerprint`. They must
/// agree on what "under this folder" means, and on macOS that agreement is not
/// free: `/var` and `/private/var` name the same place by two strings that
/// never compare equal, which is what [`canonical`] exists for.
///
/// **A folder the catalog knows nothing about is refused here**, which is why
/// this takes the catalog. Every one of these commands works from the catalog
/// rather than from the disk, so a folder that was never scanned produces a
/// run with nothing to do — and each of them then says something cheerful and
/// wrong: `aede extract <a folder added yesterday>` answered "nothing to
/// extract", which reads as *your files already have their covers* and is in
/// fact *I have never heard of that folder*. One reader lost an evening to it,
/// and worked it out themselves.
///
/// It is an error rather than a warning, and refuses the whole run rather than
/// dropping the unknown folder: a command answers the question it was asked or
/// refuses, and quietly acting on two of the three folders named is the
/// swallowed argument in another costume. Checked here rather than in five
/// commands, so the sixth cannot forget it — the same reason [`canonical`]
/// exists.
pub fn scope_of(args: &Args, catalog: &Catalog) -> Result<Vec<String>, Box<dyn Error>> {
    scope_from(&args.positionals, catalog)
}

/// [`scope_of`], for a command whose positionals are not all folders.
///
/// `fetch` takes names and folders in the same place — `aede fetch --lyrics
/// alastis ~/Music/Alastis` is both — so it sorts them out itself and hands
/// the folders here. Splitting the reading from the *rules* is the point: what
/// "under this folder" means, and what happens to a folder the catalog has
/// never heard of, are decided once for every command that takes one.
pub fn scope_from(folders: &[String], catalog: &Catalog) -> Result<Vec<String>, Box<dyn Error>> {
    let mut scope = Vec::new();
    let mut identities = BTreeMap::<&Path, Option<PathBuf>>::new();
    for raw in folders {
        let path = Path::new(raw);
        if !path.exists() {
            return Err(format!("\"{}\" does not exist", ui::literal(raw)).into());
        }
        let resolved = canonical(path);
        let key = path_key(&resolved)?;
        let is_folder = path.is_dir();
        let direct = catalog
            .files
            .iter()
            .any(|file| text::is_under(&file.path, &key));
        if direct && !is_folder {
            scope.push(key);
            continue;
        }

        // A followed directory can be stored under its alias. Check shared
        // ancestors once and keep the catalogue spelling for downstream filters.
        let candidates: BTreeSet<_> = catalog
            .files
            .iter()
            .filter(|file| !text::is_under(&file.path, &key))
            .filter_map(|file| {
                let path = Path::new(&file.path);
                if is_folder { path.parent() } else { Some(path) }
            })
            .collect();
        let mut aliases = BTreeSet::new();
        for path in candidates {
            let alias = path
                .ancestors()
                .take(if is_folder { usize::MAX } else { 1 })
                .filter(|path| path.is_absolute())
                .filter(|&path| {
                    identities
                        .entry(path)
                        .or_insert_with(|| path.canonicalize().ok())
                        .as_ref()
                        .is_some_and(|target| target.starts_with(&resolved))
                })
                .last();
            if let Some(alias) = alias {
                aliases.insert(path_key(alias)?);
            }
        }
        if !direct && aliases.is_empty() {
            return Err(unknown_folder(raw, catalog).into());
        }
        if direct {
            scope.push(key);
        }
        scope.extend(aliases);
    }
    Ok(scope)
}

/// What to say about a folder that exists on disk and not in the catalog.
///
/// The age of the catalog is the fact that explains it, and it is given rather
/// than the advice: "run a scan" is something a reader weighs at nothing, while
/// "this catalog was built three days ago" is something they can weigh against
/// what they did three days ago. The command that fixes it is spelled out with
/// the folder already in it, because the next thing they will do is type it.
fn unknown_folder(raw: &str, catalog: &Catalog) -> String {
    let age = match catalog.scanned_at {
        0 => "this catalog has never been scanned".to_string(),
        at => format!("this catalog was scanned {}", ui::since(at)),
    };
    let folder = ui::literal(raw);
    let add = if folder != raw {
        "Pass the folder as an argument to aede scan.".into()
    } else if cfg!(unix) {
        format!("Add it: aede scan -- {}", navigation::shell_arg(raw))
    } else if raw.contains(['"', '$', '`', '%', '!']) || raw.ends_with('\\') {
        "Pass the folder as an argument to aede scan.".into()
    } else {
        format!("Add it: aede scan -- \"{raw}\"")
    };
    format!(
        "no file in the catalog is under \"{folder}\".\n\
         It is on disk, so {age} and has not seen it — a folder added since is \
         not in it yet.\n\
         {add}"
    )
}

/// `true` when the path is inside one of the folders given, or is one of them.
pub fn in_scope(path: &str, scope: &[String]) -> bool {
    scope.is_empty() || scope.iter().any(|root| text::is_under(path, root))
}

fn releases_by_album_artist(catalog: &Catalog) -> BTreeMap<Id, Vec<&Release>> {
    let mut releases_by_artist: BTreeMap<Id, Vec<&Release>> = BTreeMap::new();
    for release in &catalog.releases {
        if let Some(artist) = release.album_artist_id {
            releases_by_artist.entry(artist).or_default().push(release);
        }
    }
    releases_by_artist
}

fn artist_artwork_destination(
    catalog: &Catalog,
    releases: &[&Release],
    data_dir: &Path,
    mbid: &str,
) -> Option<PathBuf> {
    aede_core::coverart::artist_destination(catalog, releases, data_dir, mbid)
}

/// Where the catalog lives: what `--data` names, or the default location.
pub fn data_dir(args: &Args) -> PathBuf {
    if std::env::var_os("AEDE_DELEGATED_CHILD").is_some()
        && let Some(forced) = std::env::var_os("AEDE_DELEGATED_DATA_DIR")
    {
        return PathBuf::from(forced);
    }
    args.value("data")
        .map(PathBuf::from)
        .unwrap_or_else(store::default_data_dir)
}

pub fn migrate_sqlite(args: &Args) -> Res {
    let dir = data_dir(args);
    match args.positionals.as_slice() {
        [] => {}
        [target] if target == "personal" => {
            aede_core::user::sqlite::migrate(&dir)?;
            println!("Personal storage uses personal.sqlite3.");
            return Ok(());
        }
        [target] if target == "personal-json" => {
            aede_core::user::sqlite::revert(&dir)?;
            println!("Personal storage uses user.json.");
            return Ok(());
        }
        _ => return Err("usage: aede migrate-sqlite [personal|personal-json]".into()),
    }
    if store::sqlite::migrate(&dir)? {
        println!(
            "SQLite catalog selected: {}",
            ui::literal(&store::catalog_path(&dir).display().to_string())
        );
    } else {
        println!("This library already uses SQLite.");
    }
    Ok(())
}

fn load(args: &Args) -> Result<Catalog, Box<dyn Error>> {
    load_catalog(args, store::load)
}

fn load_catalog(
    args: &Args,
    read: fn(&Path) -> Result<Option<Catalog>, store::StoreError>,
) -> Result<Catalog, Box<dyn Error>> {
    let directory = data_dir(args);
    read(&store::catalog_path(&directory))?.ok_or_else(|| {
        format!(
            "no catalog in {}.\nRun this first: aede scan <folder>",
            directory.display()
        )
        .into()
    })
}

/// What the user wrote, reattached to this catalog.
///
/// Shared so that a listing evaluating a query has the ratings and tags a
/// query may ask about, without every command learning where the file is.
fn user_data(args: &Args, catalog: &Catalog) -> Result<aede_core::user::UserData, Box<dyn Error>> {
    let path = aede_core::user::user_path(&data_dir(args));
    let mut data = aede_core::user::load(&path)?.unwrap_or_default();
    aede_core::user::reconcile(&mut data, catalog);
    Ok(data)
}

/// What other sources said, as it sits on disk.
///
/// Loaded and not reconciled, unlike the annotations: the layer is keyed on
/// what an entity calls itself and resolves on read, so a rebuilt catalog
/// needs nothing rewritten here.
/// What MusicBrainz said about this artist, when anything has been fetched.
///
/// Returns the facts rather than the record: every caller here wants the
/// contents, and handing back the wrapper would have each of them repeat the
/// same two `match` arms to get inside it.
pub(super) fn artist_facts_for(
    args: &Args,
    catalog: &Catalog,
    artist: Id,
) -> Option<aede_core::sources::ArtistFacts> {
    let held = sources_held(args).ok()?;
    artist_facts_in(&held, catalog, artist).cloned()
}

fn artist_facts_in<'a>(
    held: &'a aede_core::sources::Sources,
    catalog: &Catalog,
    artist: Id,
) -> Option<&'a aede_core::sources::ArtistFacts> {
    let entity =
        aede_core::user::EntityRef::of(catalog, aede_core::model::EntityKind::Artist, artist)?;
    let record = held.get(&entity, aede_core::sources::MUSICBRAINZ)?;
    if !held.is_trusted(catalog, record) {
        return None;
    }
    match &record.facts {
        aede_core::sources::Facts::Artist(facts) => Some(facts),
        _ => None,
    }
}

fn sources_held(args: &Args) -> Result<aede_core::sources::Sources, Box<dyn Error>> {
    let path = aede_core::sources::sources_path(&data_dir(args));
    Ok(aede_core::sources::load(&path)?.unwrap_or_default())
}

/// The role vocabulary, as `(key stored, name shown)`.
///
/// One table read in both directions. It used to be a one-way `match`, and the
/// consequence was a message contradicting itself in a single breath: asked for
/// `--role "album artist"` — the only spelling ever shown on screen — the
/// program answered that the artist was *not* credited as album artist and then
/// listed "album artist (14)" among their credits. The user can only type what
/// they are shown; whatever is shown must therefore be accepted.
const ROLE_NAMES: &[(&str, &str)] = &[
    ("main", "main artist"),
    ("album", "album artist"),
    ("composer", "composer"),
    ("conductor", "conductor"),
    ("remixer", "remixer"),
    ("lyricist", "lyricist"),
    ("performer", "performer"),
    ("producer", "producer"),
    ("engineer", "engineer"),
    ("featured", "featured"),
];

/// Display name for an internal role key; unknown keys are shown as they are.
fn role_label(role: &str) -> String {
    ROLE_NAMES
        .iter()
        .find(|(key, _)| *key == role)
        .map(|(_, label)| (*label).to_string())
        .unwrap_or_else(|| role.to_string())
}

/// The key behind whatever the user typed, or `None` if it names no role.
///
/// Accepts the stored key and the displayed name alike, up to case and
/// accents. It looks first at the roles the catalog **holds** — so a role
/// arriving from MusicBrainz at M1, absent from the table above, is reachable
/// by its own name without a line of code — then at the known vocabulary, so
/// that a real role nobody holds here can be told apart from a word that is no
/// role at all. The two deserve different answers: one is an empty result, the
/// other a misunderstanding.
fn role_key(catalog: &Catalog, typed: &str) -> Option<String> {
    let wanted = text::normalize(typed);
    let in_use = catalog
        .roles_in_use()
        .into_iter()
        .find(|key| text::normalize(key) == wanted || text::normalize(&role_label(key)) == wanted)
        .map(|key| key.to_string());
    in_use.or_else(|| {
        ROLE_NAMES
            .iter()
            .find(|(key, label)| text::normalize(key) == wanted || text::normalize(label) == wanted)
            .map(|(key, _)| (*key).to_string())
    })
}

/// The roles a catalog holds, spelled the way they are shown.
///
/// What an error message offers has to be typeable back in: listing the stored
/// keys would name `album` where every screen says `album artist`.
fn roles_offered(catalog: &Catalog) -> String {
    catalog
        .roles_in_use()
        .into_iter()
        .map(role_label)
        .collect::<Vec<_>>()
        .join(", ")
}

/// Technical description of a stream, shown identically by `file` and by
/// `track` — one is read from the disk, the other from the catalog, and the
/// reader has no reason to see a difference.
fn properties_table(properties: &AudioProperties, has_embedded_art: bool, size: u64) -> Table {
    let mut t = Table::plain(2);
    let dash = || "—".to_string();
    t.push(vec!["Container".into(), ui::literal(&properties.container)]);
    t.push(vec!["Codec".into(), ui::literal(&properties.codec)]);
    t.push(vec![
        "Quality".into(),
        ui::literal(&properties.quality_label()),
    ]);
    t.push(vec![
        "Sample rate".into(),
        properties
            .sample_rate
            .map(|r| format!("{r} Hz"))
            .unwrap_or_else(dash),
    ]);
    t.push(vec![
        "Bit depth".into(),
        properties
            .bit_depth
            .map(|b| format!("{b} bits"))
            .unwrap_or_else(dash),
    ]);
    t.push(vec![
        "Channels".into(),
        properties
            .channels
            .map(|c| c.to_string())
            .unwrap_or_else(dash),
    ]);
    t.push(vec![
        "Duration".into(),
        properties
            .duration_ms
            .map(text::format_duration)
            .unwrap_or_else(dash),
    ]);
    t.push(vec![
        "Bitrate".into(),
        properties
            .bitrate_kbps
            .map(|b| format!("{b} kbps"))
            .unwrap_or_else(dash),
    ]);
    t.push(vec![
        "Lossless".into(),
        match properties.known_losslessness() {
            Some(true) => "yes",
            Some(false) => "no",
            None => "unknown",
        }
        .into(),
    ]);
    t.push(vec![
        "Embedded cover art".into(),
        if has_embedded_art { "yes" } else { "no" }.into(),
    ]);
    if size > 0 {
        t.push(vec!["Size".into(), text::format_size(size)]);
    }
    t
}

/// The tags as they were read, one row per field.
fn tags_table(fields: &BTreeMap<String, Vec<String>>) -> Table {
    let mut t = Table::new(&["Field", "Value"]).limit(1, 70);
    for (key, values) in fields {
        t.push(vec![ui::literal(key), ui::literal(&values.join(" / "))]);
    }
    t
}

/// Prints attributed MusicBrainz credits in one consistent shape.
fn print_sourced_credits(catalog: &Catalog, mut credits: Vec<core_sources::SourcedCreditLink>) {
    if credits.is_empty() {
        return;
    }
    credits.sort_by(|a, b| {
        a.work
            .as_ref()
            .map(|work| work.title.as_str())
            .cmp(&b.work.as_ref().map(|work| work.title.as_str()))
            .then_with(|| a.credit.order.cmp(&b.credit.order))
            .then_with(|| a.credit.role.cmp(&b.credit.role))
            .then_with(|| a.credit.artist_name.cmp(&b.credit.artist_name))
    });
    println!("{}", ui::section("Sourced credits"));
    let mut table = Table::new(&[
        "Artist",
        "Role",
        "Credited as",
        "Details",
        "Scope",
        "Dates",
        "Evidence",
    ])
    .limit(0, 28)
    .limit(2, 24)
    .limit(3, 36)
    .limit(4, 28)
    .limit(6, 42);
    for link in credits {
        let details = link
            .credit
            .attributes
            .iter()
            .map(|attribute| {
                let shown = attribute
                    .credited_as
                    .as_deref()
                    .or(attribute.value.as_deref())
                    .unwrap_or(&attribute.name);
                match shown == attribute.name {
                    true => shown.to_string(),
                    false => format!("{} ({shown})", attribute.name),
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        let recording = catalog
            .recording(link.recording_id)
            .map(|recording| recording.title.as_str())
            .unwrap_or("unknown recording");
        let scope = link.work.as_ref().map_or_else(
            || format!("recording: {recording}"),
            |work| format!("work: {} · source recording: {recording}", work.title),
        );
        let mut dates = match (&link.credit.began, &link.credit.ended) {
            (Some(begin), Some(end)) => format!("{begin}–{end}"),
            (Some(begin), None) => format!("from {begin}"),
            (None, Some(end)) => format!("until {end}"),
            (None, None) => String::new(),
        };
        if link.credit.over == Some(true) && link.credit.ended.is_none() {
            dates.push_str(match dates.is_empty() {
                true => "ended",
                false => " · ended",
            });
        }
        let confidence = if link.excluded {
            "excluded by you".to_string()
        } else {
            source_status(link.confidence, link.review, link.trusted)
        };
        let relation = link
            .credit
            .relation_id
            .as_deref()
            .or(link.credit.role_id.as_deref())
            .map(|id| format!(" · {id}"))
            .unwrap_or_default();
        table.push(vec![
            ui::literal(&link.credit.artist_name),
            ui::literal(&role_label(&link.credit.role)),
            ui::literal(&link.credit.credited_as.unwrap_or_default()),
            ui::literal(&details),
            ui::literal(&scope),
            ui::literal(&dates),
            ui::literal(&format!(
                "{} · {confidence} · {}{relation}",
                link.source,
                ui::since(link.fetched_at)
            )),
        ]);
    }
    print!("{}", table.render());
}

fn sort_sourced_edition_credits(credits: &mut [core_sources::SourcedEditionCreditLink]) {
    credits.sort_by(|a, b| {
        a.credit
            .order
            .cmp(&b.credit.order)
            .then_with(|| a.credit.role.cmp(&b.credit.role))
            .then_with(|| a.credit.artist_name.cmp(&b.credit.artist_name))
    });
}

fn print_sourced_edition_credits(
    catalog: &Catalog,
    mut credits: Vec<core_sources::SourcedEditionCreditLink>,
) {
    if credits.is_empty() {
        return;
    }
    sort_sourced_edition_credits(&mut credits);
    println!("{}", ui::section("Edition credits from sources"));
    let mut table = Table::new(&[
        "Artist",
        "Role",
        "Credited as",
        "Details",
        "Edition",
        "Evidence",
    ])
    .limit(0, 28)
    .limit(2, 24)
    .limit(3, 36)
    .limit(4, 36)
    .limit(5, 42);
    for link in credits {
        let details = link
            .credit
            .attributes
            .iter()
            .map(|attribute| attribute.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let edition = catalog
            .release(link.release_id)
            .map(|release| release.title.as_str())
            .unwrap_or("unknown edition");
        table.push(vec![
            ui::literal(&link.credit.artist_name),
            ui::literal(&role_label(&link.credit.role)),
            ui::literal(&link.credit.credited_as.unwrap_or_default()),
            ui::literal(&details),
            ui::literal(edition),
            ui::literal(&format!(
                "{} · {} · {}",
                link.source,
                if link.excluded {
                    "excluded by you".to_string()
                } else {
                    source_status(link.confidence, link.review, link.trusted)
                },
                ui::since(link.fetched_at)
            )),
        ]);
    }
    print!("{}", table.render());
}

/// Human reading of confidence after an explicit review has had its say.
fn source_status(
    confidence: core_sources::Confidence,
    review: Option<core_sources::ReviewDecision>,
    trusted: bool,
) -> String {
    let evidence = match confidence {
        core_sources::Confidence::Identified => "identified".to_string(),
        core_sources::Confidence::Matched(score) => format!("matched {score}%"),
    };
    match review {
        Some(core_sources::ReviewDecision::Accepted) => format!("{evidence} · accepted"),
        Some(core_sources::ReviewDecision::Rejected) => format!("{evidence} · rejected"),
        None if !trusted => format!("{evidence} · pending review"),
        None => evidence,
    }
}

/// Playing time and size on disk of a set of tracks.
///
/// Count, duration and size are the three measures every listing and every
/// entity page carries: what a part of the library weighs should not depend on
/// the command used to look at it.
fn totals(catalog: &Catalog, tracks: &[Id]) -> (u64, u64) {
    let mut files = std::collections::HashSet::new();
    tracks
        .iter()
        .filter_map(|&id| catalog.track(id))
        .fold((0, 0), |(duration, size), track| {
            let bytes = catalog
                .file(track.file_id)
                .filter(|file| files.insert(file.id))
                .map_or(0, |file| file.size);
            (
                duration.saturating_add(track.duration_ms.unwrap_or(0)),
                size.saturating_add(bytes),
            )
        })
}

fn print_track_totals(catalog: &Catalog, tracks: &[Id]) {
    let (duration, size) = totals(catalog, tracks);
    println!(
        "  {}",
        ui::dim(&format!(
            "{} · {} · {}",
            ui::plural(tracks.len(), "track"),
            text::format_duration(duration),
            text::format_size(size)
        ))
    );
}

fn main_track_artist(catalog: &Catalog, track_id: Id) -> Option<String> {
    catalog
        .credits_on(EntityKind::Track, track_id)
        .into_iter()
        .find(|(_, role)| *role == "main")
        .map(|(artist, _)| artist.name.clone())
}

fn album_artist_name(catalog: &Catalog, release: &Release) -> String {
    ui::literal(aede_core::catalog_export::album_artist_label(catalog, release).unwrap_or("—"))
}

fn track_formats(catalog: &Catalog, tracks: &[Id]) -> String {
    let formats: std::collections::BTreeSet<String> = tracks
        .iter()
        .filter_map(|&id| catalog.track(id))
        .filter_map(|track| catalog.file_of_track(track))
        .map(|file| ui::literal(&file.properties.quality_label()))
        .collect();
    formats.into_iter().collect::<Vec<_>>().join(", ")
}

fn year_label(year: Option<u32>) -> String {
    year.map(|year| year.to_string())
        .unwrap_or_else(|| "—".into())
}

fn album_summary_table(track_header: &str, artist_width: usize) -> Table {
    Table::new(&[
        "Year",
        "Album",
        "Artist",
        track_header,
        "Duration",
        "Size",
        "Format",
    ])
    .align(3, ui::Align::Right)
    .align(4, ui::Align::Right)
    .align(5, ui::Align::Right)
    .limit(1, 40)
    .limit(2, artist_width)
    .limit(6, 30)
}

fn print_skipped_counts(entries: &[(usize, &str, &str)], noun: &str) {
    for &(count, one, many) in entries {
        if count > 0 {
            let rest = if count == 1 { one } else { many };
            println!(
                "  {}",
                ui::dim(&format!("{} {rest}", ui::plural(count, noun)))
            );
        }
    }
}

fn print_failure_table(title: &str, item_header: &str, failures: &[(String, String)]) {
    println!("{}", ui::section(title));
    let mut table = Table::new(&[item_header, "Reason"]).path_limit(0, 60);
    for (path, reason) in failures.iter().take(20) {
        table.push(vec![ui::literal(path), ui::literal(reason)]);
    }
    print!("{}", table.render());
}

fn take_queued<T>(queue: &std::sync::Mutex<Vec<T>>) -> Option<T> {
    queue
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .pop()
}

/// Says that a listing was cut, and what to do about it.
///
/// Every listing stops at `--limit` rows so as not to fill the terminal, and
/// all five of them used to stop **in silence**. A cut list reads as "that is
/// all there is", which is the one thing it is not: an album sitting past the
/// fiftieth row simply did not exist as far as the user could tell. The header
/// counting the matches is not enough — nobody compares it against the rows
/// they were given.
///
/// Nothing is printed when everything was shown, so the notice keeps meaning
/// something.
fn announce_window(window: Window, total: usize, what: &str) {
    if let Some(said) = window_note(window, total, what) {
        println!("  {}", ui::yellow(&said));
    }
}

/// The sentence [`announce_window`] prints, or `None` when there is nothing to
/// say.
///
/// Split out of the printing because what it decides is not obvious and was
/// wrong: the *advice* at the end has to follow from the window, and a line
/// that offers a page which is not there is worse than no line. `aede doctor
/// --offset=25 --all` answered `26–52 of 52 issues — --offset=52 for the next
/// page`, and `--offset=52` leads to "starts past the end". The command had
/// done exactly what it was asked; the sentence under it had not.
fn window_note(window: Window, total: usize, what: &str) -> Option<String> {
    let Some((first, last)) = window.shown(total) else {
        // Two different emptinesses, and naming the wrong one sends the reader
        // looking for a page that was never there. `--offset` explains an empty
        // screen only when there was something to page through; a listing that
        // matched nothing at all is not a paging accident. The confusion became
        // easy to meet the day the listings learned `--query`: `aede artists
        // --query "year:2050"` answered "0 artist in all, and --offset=0 starts
        // past the end", which blames a page number nobody typed.
        return Some(match total {
            0 => format!("nothing here: no {what} to show"),
            _ => format!(
                "nothing here: {} in all, and --offset={} starts past the end",
                ui::plural(total, what),
                window.offset
            ),
        });
    };
    if first == 1 && last == total {
        return None;
    }

    // Two questions, and only the answers that are true of *this* screen.
    //
    // **A page is offered only when it exists.** The last row shown being the
    // last row there is means there is no next page, and `--offset={last}` then
    // names the one number guaranteed to answer "starts past the end". A reader
    // on the last screen wants to be told that they are, not sent onward.
    //
    // **`--all` is advice only while it would change something.** Given
    // already, the rows are unbounded and what shaped this screen was
    // `--offset` alone; repeating it names an option the reader has typed and
    // tells them to type it, which is how a reader learns to stop reading these
    // lines.
    let unbounded = window.limit == usize::MAX;
    let onward = match (last < total, unbounded) {
        (true, true) => format!("--offset={last} for the next page"),
        (true, false) => format!("--offset={last} for the next page, --all for every row"),
        // On the last screen `--all` is not advice either, whatever the limit:
        // what cut this one is the offset, and lifting the limit would show the
        // same rows again. The only move left is back to the start.
        (false, _) => "these are the last; drop --offset to start from the first".to_string(),
    };
    Some(format!(
        "{first}–{last} of {} — {onward}",
        ui::plural(total, what)
    ))
}

/// Marker put after an album title when the same album sits elsewhere too.
///
/// Two words rather than a symbol: a legend nobody reads is worse than four
/// characters of prose, and the two cases call for opposite reactions.
fn copy_marker(catalog: &Catalog, release_id: Id) -> String {
    use aede_core::model::{DUPLICATE, OTHER_EDITION};
    if !catalog.related_releases(release_id, DUPLICATE).is_empty() {
        return " (duplicate)".to_string();
    }
    if !catalog
        .related_releases(release_id, OTHER_EDITION)
        .is_empty()
    {
        return " (other edition)".to_string();
    }
    String::new()
}

/// Hands the tracks on screen to another program, when asked for.
///
/// `None` means nothing was asked and the command should print its usual page.
/// Every command that shows a track list offers the same two exits, so the
/// option means the same thing wherever it is typed.
fn selection_output(catalog: &Catalog, tracks: &[Id], args: &Args) -> Option<Res> {
    // The one gate every one of these formats passes through, whichever
    // command got them here: `--m3u --csv` used to hand back the playlist and
    // drop the CSV without a word, because this function looked at `--m3u`
    // first and never noticed the other flag was there at all.
    if let Some(message) = args.output_conflict(&["m3u", "csv", "json"]) {
        return Some(Err(message.into()));
    }
    if args.has("m3u") {
        return Some(play_list(catalog, tracks, args));
    }
    if args.has("csv") || args.has("json") {
        return Some(export::tracks_table(catalog, tracks, args));
    }
    if args.has("output") {
        return Some(refuse_output_without_a_format(args));
    }
    None
}

/// Refuses `--output` on a page that has no file to write it to.
///
/// `-o`/`--output` only ever writes something through [`selection_output`] or
/// a listing's `--csv`/`--json` table — everywhere else is a page meant for
/// the screen, and until now `-o` vanished in front of one without a word.
/// That is exactly the "wrong answer standing in for a missing one" this
/// program refuses everywhere else an option cannot be honoured, and the rule
/// stated at the top of `docs/commands.md`: an option a command cannot
/// honour is refused, never ignored.
pub fn refuse_output_without_a_format(args: &Args) -> Res {
    if args.has("output") {
        return Err(
            "--output writes what --csv, --json or --m3u produce; this page has none of those to give it.\n\
             Drop --output to see it on screen, or add one of the three to write it out."
                .into(),
        );
    }
    Ok(())
}

/// Prints the tracks shown as an M3U playlist instead of the usual page.
///
/// Every command that puts a track list on screen can hand it to a player;
/// that the selection was reached through an album, an artist or a search is
/// the caller's business, not the playlist's.
fn play_list(catalog: &Catalog, tracks: &[Id], args: &Args) -> Res {
    let data = user_data(args, catalog)?;
    let mut tracks = tracks.to_vec();
    aede_core::user::AlbumSelection::new(&data, aede_core::user::LOCAL_USER)
        .retain_tracks(catalog, &mut tracks);
    if tracks.is_empty() {
        return Err("nothing to put in a playlist".into());
    }
    export::emit(args, &export::m3u(catalog, &tracks)?)
}

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;

/// The native CLI owner shares the account-private complete-album rule; machine exports stay unchanged.
fn album_listening_title(title: &str, completed: bool) -> String {
    let title = ui::literal(title);
    if completed {
        title
    } else {
        format!("{} {title}", ui::red("◷"))
    }
}

/// Human-only album decoration; the core owns filename matching and source boundaries.
/// Discovery budgets remain visible as an unknown hint rather than a claim of absence.
fn album_booklet_title(
    catalog: &Catalog,
    release: &aede_core::model::Release,
    title: &str,
) -> String {
    match aede_core::booklets::AlbumSource::new(catalog, release)
        .and_then(|source| source.discover())
    {
        Ok(documents) if !documents.is_empty() => format!("📄 {title}"),
        Ok(_) => title.to_owned(),
        Err(_) => format!("[PDF?] {title}"),
    }
}
