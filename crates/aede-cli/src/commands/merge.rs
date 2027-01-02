//! The `merge` command: saying that two spellings are one musician.
//!
//! The half of artist identity no authority can settle. `MUSICBRAINZ_ARTISTID`
//! answers for the files that went through Picard, and `model::identity` uses
//! it without a heuristic; for an old rip, a download or a friend's drive there
//! is nothing to consult, and comparing the strings is exactly what must not
//! happen — a fragment match merges Angus Young with Neil Young. **Nobody on
//! earth knows that your `O. Osbourne` is Ozzy except you**, so the program
//! asks.
//!
//! Three properties hold everywhere in here.
//!
//! **Nothing on disk is touched.** Not the audio files, not their tags, not
//! what any source said. A merge is a statement about how the shelf is *read*,
//! it lives in `user.json` with everything else that was said rather than
//! derived, and `--forget` takes it back.
//!
//! **It takes effect on the next scan**, because the spelling a track is filed
//! under is decided as the artist is interned and there is no later moment at
//! which one row can become another without rebuilding what points at it. The
//! command says so rather than leaving the reader to notice.
//!
//! **Two identifiers are two people.** Where both spellings carry a
//! MusicBrainz identifier and the identifiers differ, the merge is refused: the
//! disagreement is with MusicBrainz, it is a fact somebody else can check, and
//! the place to fix it is there. That is the one case in this file where the
//! program knows better than the person typing.

use aede_core::model::Catalog;
use aede_core::user::{self, SameArtist, UserData};

use super::{Res, data_dir, load};
use crate::args::Args;
use crate::ui::{self, Align, Table};

/// Load the owner's artist filing rules for a scan.
pub(super) fn stated(
    dir: &std::path::Path,
) -> Result<Vec<aede_core::model::identity::Chosen>, Box<dyn std::error::Error>> {
    let path = user::user_path(dir);
    let data = user::load(&path).map_err(|error| {
        format!(
            "cannot read {}: {error}",
            ui::literal(&path.display().to_string())
        )
    })?;
    Ok(data.as_ref().map(chosen).unwrap_or_default())
}

/// Names entered for disc tracks and films listed by chapter, applied by the same scan.
pub(super) fn disc_choices(
    dir: &std::path::Path,
) -> Result<(Vec<aede_core::disc_names::DiscName>, Vec<String>), Box<dyn std::error::Error>> {
    let path = user::user_path(dir);
    let data = user::load(&path).map_err(|error| {
        format!(
            "cannot read {}: {error}",
            ui::literal(&path.display().to_string())
        )
    })?;
    Ok(data
        .map(|data| (data.disc_names, data.split_films))
        .unwrap_or_default())
}

/// The same list, from data already in hand.
fn chosen(data: &UserData) -> Vec<aede_core::model::identity::Chosen> {
    data.same_artist
        .iter()
        .filter(|m| m.owner == user::LOCAL_USER)
        .map(|m| aede_core::model::identity::Chosen {
            spelling: m.spelling.clone(),
            filed_as: m.filed_as.clone(),
        })
        .collect()
}

pub fn merge(args: &Args) -> Res {
    if args.has("list") && args.has("forget") {
        return Err("--list and --forget ask for different merge operations".into());
    }
    let dir = data_dir(args);
    let path = user::user_path(&dir);
    let mut data = user::load(&path)?.unwrap_or_default();

    if args.has("list") {
        // The catalog is wanted but not required: a statement can be read back
        // before anything has ever been scanned, and refusing to show one for
        // want of a shelf would hide exactly the statements that have not been
        // applied yet.
        return listed(args, &data, load(args).ok());
    }
    if args.has("forget") {
        return forget(args, &mut data, &path);
    }

    let catalog = load(args)?;
    let [spelling, filed_as] = named(args)?;
    state(&catalog, &mut data, &path, &spelling, &filed_as)
}

/// The two names a merge is about, in the order they were typed.
///
/// **The order is the statement**: the first gives way to the second, which is
/// the way it reads aloud and the way `--list` shows it back. Two positionals
/// exactly, because "merge these" with one name is not a statement and with
/// three it is two statements the command would have to guess how to pair.
fn named(args: &Args) -> Result<[String; 2], Box<dyn std::error::Error>> {
    match args.positionals.as_slice() {
        [one, other] => Ok([one.clone(), other.clone()]),
        _ => Err("name both spellings, the one that gives way first: \
                  aede merge \"O. Osbourne\" \"Ozzy Osbourne\""
            .into()),
    }
}

/// `aede merge <spelling> <filed as>`: record that the two are one artist.
fn state(
    catalog: &Catalog,
    data: &mut UserData,
    path: &std::path::Path,
    spelling: &str,
    filed_as: &str,
) -> Res {
    let change = aede_core::artist_merge::set(catalog, data, spelling, filed_as)
        .map_err(|message| ui::literal(&message))?;
    let (from, to) = (&change.from, &change.to);
    println!("{}", ui::section("Merge"));
    if !change.changed {
        println!(
            "  {}",
            ui::dim(&ui::literal(&format!("{from} → {to} was already said")))
        );
        return Ok(());
    }
    user::save(data, path)?;
    println!(
        "  {} {}",
        ui::green("→"),
        ui::literal(&format!("{from} → {to}"))
    );
    if let Some(was) = change.previous {
        println!(
            "  {}",
            ui::dim(&ui::literal(&format!("it used to be filed under {was}")))
        );
    } else {
        for (key, typed) in [(from, spelling), (to, filed_as)] {
            if change.missing.contains(key) {
                println!(
                    "  {}",
                    ui::yellow(&ui::literal(&format!(
                        "no artist called {key} on the shelf — \"{typed}\" may be a typo, or a folder that has not been scanned yet"
                    )))
                );
            }
        }
        println!("  {}", ui::dim(NOTHING_TOUCHED));
    }
    println!("  {}", ui::dim(RESCAN));
    Ok(())
}

/// What every path in this command has to say once, and says in one place.
const NOTHING_TOUCHED: &str =
    "nothing in your files changed: this is how the shelf is read, not what it holds";
const RESCAN: &str = "run aede scan to rebuild the shelf around it";

/// `aede merge --list`: the statements on file, so they can be undone.
///
/// Each row says whether it is **in effect**. A merge is applied when the graph
/// is built, so one stated after the last scan is a statement the shelf has not
/// heard yet — and a listing that showed it as done would be a listing nobody
/// could trust. Check the stored destination against the current graph,
/// including retargeted spellings that are already aliases.
fn listed(args: &Args, data: &UserData, catalog: Option<Catalog>) -> Res {
    println!("{}", ui::section("Merged artists"));
    let statements = data
        .same_artist
        .iter()
        .filter(|m| m.owner == user::LOCAL_USER)
        .collect::<Vec<_>>();
    if statements.is_empty() {
        println!("  {}", ui::dim("nobody has been merged"));
        println!(
            "  {}",
            ui::dim("aede doctor names the pairs worth looking at")
        );
        return Ok(());
    }

    // The words typed are matched against **both** halves, because a person
    // hunting for a statement remembers the artist, not which side of the arrow
    // they wrote them on. The name is never swallowed: `aede merge --list ozzy`
    // said nothing about the word in the fourth command that did it.
    let wanted: Vec<String> = args
        .positionals
        .iter()
        .filter(|n| !n.trim().is_empty())
        .cloned()
        .collect();
    let rows: Vec<&SameArtist> = statements
        .iter()
        .copied()
        .filter(|m| super::fetch::reaches(&wanted, &[&m.spelling, &m.filed_as]))
        .collect();
    if rows.is_empty() {
        println!(
            "  {}",
            ui::dim(&ui::literal(&format!(
                "no merge matches {} — {} in all",
                wanted.join(", "),
                ui::plural(statements.len(), "statement")
            )))
        );
        return Ok(());
    }

    let pending = catalog
        .as_ref()
        .map(|catalog| aede_core::artist_merge::pending_scan(catalog, data));
    let mut table = Table::new(&["Spelling", "Filed as", "Said", "State"]).align(2, Align::Right);
    for row in &rows {
        table.push(vec![
            ui::literal(&row.spelling),
            ui::literal(&row.filed_as),
            ui::since(row.created_at),
            match &pending {
                None => "not checked",
                Some(keys) if keys.contains(row.spelling.as_str()) => "waiting for a scan",
                Some(_) => "in effect",
            }
            .into(),
        ]);
    }
    println!("{}", table.render());
    if catalog.is_none() {
        println!(
            "  {}",
            ui::yellow("catalogue unavailable; run aede scan to check these statements")
        );
    } else if pending
        .is_some_and(|keys| rows.iter().any(|row| keys.contains(row.spelling.as_str())))
    {
        println!("  {}", ui::yellow(RESCAN));
    }
    println!(
        "  {}",
        ui::dim("aede merge --forget \"<spelling>\" takes one back")
    );
    Ok(())
}

/// `aede merge --forget <spelling>`: take a statement back.
///
/// Keyed on the spelling that gives way, which is the half a person can say
/// unambiguously: several spellings may be filed under one artist, so naming
/// the destination would be naming a group rather than a statement.
fn forget(args: &Args, data: &mut UserData, path: &std::path::Path) -> Res {
    let [spelling] = args.positionals.as_slice() else {
        return Err(
            "name one exact spelling to unmerge: aede merge --forget \"O. Osbourne\"".into(),
        );
    };
    if spelling.trim().is_empty() {
        return Err(
            "name one exact spelling to unmerge: aede merge --forget \"O. Osbourne\"".into(),
        );
    }

    println!("{}", ui::section("Merged artists"));
    if !aede_core::artist_merge::remove(data, spelling) {
        println!("  {}", ui::dim("no merge answers to that"));
        return Ok(());
    }
    user::save(data, path)?;
    println!("  {} {}", ui::green("→"), ui::literal(spelling));
    println!("  {}", ui::dim("taken back"));
    println!("  {}", ui::dim(RESCAN));
    Ok(())
}

#[cfg(test)]
#[path = "merge_tests.rs"]
mod tests;
