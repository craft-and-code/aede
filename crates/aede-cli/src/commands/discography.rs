//! `fetch --discography`, and the report it feeds: what is missing from the shelf.
//!
//! # Why this is a fact about the artist
//!
//! A release key is `artist|title|folder`. **An album you do not own has no
//! folder**, so a record missing from the library cannot be an entity of this
//! layer at all — there is nothing to key it on. It is stored instead as a fact
//! about the artist: *MusicBrainz credits fourteen albums to this name*, with
//! their identifiers, titles and dates.
//!
//! Which of them you are missing is then **derived on read**, by comparing that
//! list against the catalog. This is the same rule the layer already follows
//! for agreement with a tag, and for the same reason: a stored "missing" goes
//! stale the moment the record is bought, and the catalog would be left holding
//! a claim it had stopped being able to justify. Derived, it corrects itself.
//!
//! # Why it is asked for rather than assumed
//!
//! It is one more request per artist — more for the prolific, who need a second
//! page — on top of a run that already costs one per artist and one per album.
//! Nobody needs a wish list in order to file their music.
//!
//! A completed browse is cached even when it finds no release groups. Its
//! optional timestamp distinguishes that answer from an artist never browsed;
//! `--full` asks again, and failed pages leave the earlier answer intact.

// Compiled in every build, for the reason `fetch` is.
#![cfg_attr(not(feature = "fetch"), allow(dead_code))]

use aede_core::model::Catalog;
use aede_core::sources::{self, ArtistFacts, Facts, KnownRelease, SourceRecord};
use aede_core::user::EntityRef;
use aede_core::{clock, musicbrainz};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use crate::ui;

use super::Res;
use super::fetch::{Ask, Refusal, ask_with_backoff, defer, queue};

/// An artist to browse, and the identifier to browse by.
struct Target {
    entity: EntityRef,
    name: String,
    mbid: String,
}

/// How many pages one artist may cost, at most.
///
/// A hundred release groups per page, so this covers an artist with a thousand
/// of them — beyond any real discography, and the point is not the number but
/// that the loop has an end. A miscounted total from the service must not turn
/// into a request per second for ever.
const MAX_PAGES: usize = 10;

/// The pass, over artists MusicBrainz has already identified.
pub fn run(
    catalog: &Catalog,
    transport: &mut dyn Ask,
    backoff: &[std::time::Duration],
    held: &mut sources::Sources,
    path: &std::path::Path,
    asked: &super::fetch::Asked,
) -> Res {
    let (wanted, again) = (asked.names, asked.again);
    let targets = targets(catalog, held, wanted, asked.scope, again);
    println!("{}", ui::section("Discography"));
    if targets.is_empty() {
        if !wanted.is_empty() || !asked.scope.is_empty() {
            println!(
                "  {}",
                ui::dim(&ui::literal(&super::fetch::nothing_named(
                    wanted,
                    asked.scope,
                    self::targets(catalog, held, wanted, asked.scope, true).len()
                )))
            );
            return Ok(());
        }
        println!(
            "  {}",
            ui::dim(
                if self::targets(catalog, held, wanted, asked.scope, true).is_empty() {
                    "nothing to browse: run fetch first, and note that only artists \
                 with an album of their own here are browsed"
                } else {
                    "nothing to browse: stored discographies are already complete; \
                 --full asks again"
                }
            )
        );
        return Ok(());
    }

    // At least one request each, and a second page only for the prolific — so
    // the estimate is a floor rather than a promise, and says so.
    let total_ms = targets.len() as u64 * musicbrainz::REQUEST_INTERVAL.as_millis() as u64;
    println!(
        "  {}, at least one request each, about {} — more for the prolific",
        ui::plural(targets.len(), "artist"),
        ui::long_duration(total_ms)
    );

    if super::fetch::asked_nothing(
        asked,
        &targets.iter().map(|t| t.name.clone()).collect::<Vec<_>>(),
    ) {
        return Ok(());
    }

    let (mut stored, mut empty, mut failed) = (0usize, 0usize, 0usize);
    let mut pending = queue(&targets);
    let mut done = 0usize;
    let total = targets.len();
    while let Some((target, retried)) = pending.pop_front() {
        print!("\r  browsing: {}/{}", done + 1, total);
        let _ = std::io::Write::flush(&mut std::io::stdout());

        match browse(transport, backoff, &target.mbid) {
            Ok(known) => {
                match known.is_empty() {
                    true => empty += 1,
                    false => stored += 1,
                }
                store(held, target, known);
                sources::save(held, path)?;
            }
            Err(why) if why.must_stop() => return Err(why.into()),
            Err(why) if defer(&mut pending, target, retried, &why) => {
                continue;
            }
            Err(why) => {
                failed += 1;
                super::fetch::report_failed(&target.name, &why);
            }
        }
        done += 1;
    }
    println!();

    println!(
        "{} {stored} stored, {empty} with nothing credited, {failed} failed",
        ui::green("→")
    );
    println!(
        "  {}",
        ui::dim("aede missing lists the records this catalog does not hold")
    );
    Ok(())
}

/// Every page of one artist's discography, in order.
fn browse(
    transport: &mut dyn Ask,
    backoff: &[std::time::Duration],
    mbid: &str,
) -> Result<Vec<KnownRelease>, Refusal> {
    let mut all: Vec<KnownRelease> = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    let mut expected_total = None;
    for _ in 0..MAX_PAGES {
        // Advance by observed rows so a short reply leaves no gap.
        let offset = all.len();
        let url = musicbrainz::discography_url(mbid, offset);
        let answer = ask_with_backoff(transport, &url, backoff)?;
        let (rows, total) = musicbrainz::discography_page(&answer).ok_or_else(|| {
            Refusal::Failed("MusicBrainz returned an unreadable discography page".into())
        })?;
        if answer
            .get("release-group-offset")
            .is_some_and(|value| value.as_u32().map(|value| value as usize) != Some(offset))
        {
            return Err(Refusal::Failed(
                "MusicBrainz returned an unexpected discography page offset; the earlier answer was kept".into(),
            ));
        }
        if *expected_total.get_or_insert(total) != total {
            return Err(Refusal::Failed(
                "MusicBrainz changed the discography total between pages; the earlier answer was kept".into(),
            ));
        }
        // A page that came back empty ends the walk whatever the total says:
        // asking again for the same nothing is how a miscount becomes a loop.
        let arrived = rows.len();
        for row in rows {
            if !seen.insert(musicbrainz::id_key(&row.mbid).into_owned()) {
                return Err(Refusal::Failed(
                    "MusicBrainz repeated an album across discography pages".into(),
                ));
            }
            all.push(row);
        }
        if all.len() == total {
            return Ok(all);
        }
        if arrived == 0 || all.len() > total {
            return Err(Refusal::Failed(
                "MusicBrainz returned an incomplete discography; the earlier answer was kept"
                    .into(),
            ));
        }
    }
    Err(Refusal::Failed(
        "the discography exceeds the page limit; the earlier answer was kept".into(),
    ))
}

/// Files the discography **into the artist's existing MusicBrainz record**.
///
/// Read, add the list, write back — rather than a record of its own. The layer
/// is keyed on (entity, source), so a second record from the same source about
/// the same artist is not a second opinion but a lost one: `set` would replace
/// the first, and the area, the dates and the links would vanish.
fn store(held: &mut sources::Sources, target: &Target, known: Vec<KnownRelease>) {
    let now = clock::now_seconds();
    let (mut facts, confidence, fetched_at) = match held.get(&target.entity, sources::MUSICBRAINZ) {
        Some(SourceRecord {
            facts: Facts::Artist(existing),
            confidence,
            fetched_at,
            ..
        }) => (existing.clone(), *confidence, *fetched_at),
        _ => (ArtistFacts::default(), sources::Confidence::Identified, now),
    };
    facts.discography = known;
    facts.discography_fetched_at = Some(now);
    held.set(SourceRecord {
        key: target.entity.key.clone(),
        source: sources::MUSICBRAINZ.to_string(),
        source_id: Some(target.mbid.clone()),
        fetched_at,
        // Browsed by identifier: nothing here was matched by name.
        confidence,
        facts: Facts::Artist(facts),
    });
}

/// Artists worth browsing: identified, and with a shelf of their own.
///
/// Two conditions, and the second is the one that matters. The catalog holds an
/// artist for every credit it reads, so a guest on one track of a compilation is
/// an artist of this library in exactly the way a musician whose records fill a
/// folder is not. Browsing them costs a request a second for a discography
/// [`absent`] will never report — the two must agree on who has a shelf, or the
/// pass spends minutes fetching answers nothing can use.
fn targets(
    catalog: &Catalog,
    held: &sources::Sources,
    wanted: &[String],
    scope: &super::fetch::Scope,
    again: bool,
) -> Vec<Target> {
    let principal_artists: BTreeSet<_> = catalog
        .releases
        .iter()
        .filter(|release| scope.has_release(release.id))
        .filter_map(|release| release.album_artist_id)
        .collect();
    let mut selected = BTreeMap::new();
    let mut matched_artists = BTreeSet::new();
    for record in &held.records {
        let Facts::Artist(_) = &record.facts else {
            continue;
        };
        if record.source != sources::MUSICBRAINZ {
            continue;
        }
        let Some(mbid) = record
            .source_id
            .as_deref()
            .filter(|id| musicbrainz::valid_id(id))
        else {
            continue;
        };
        let entity = record.entity();
        let Some(artist) = entity
            .resolve(catalog)
            .filter(|id| principal_artists.contains(id))
            .and_then(|id| catalog.artist(id))
        else {
            continue;
        };
        if !aede_core::missing::discography_claim_is_trusted(catalog, held, artist, record) {
            continue;
        }
        if super::fetch::reaches(wanted, &[&artist.name, &artist.key, &record.key]) {
            matched_artists.insert(artist.id);
        }
        // Write back to the chosen claim so its original scope and review survive.
        // Choose before filtering cached answers so an old alias cannot reopen a
        // completed browse on the artist's current key.
        let priority = (
            record.key != artist.key,
            Reverse(record.fetched_at),
            record.key.as_str(),
        );
        if selected
            .get(&artist.id)
            .is_none_or(|(current, _, _)| priority < *current)
        {
            let target = Target {
                entity,
                name: artist.name.clone(),
                mbid: mbid.to_owned(),
            };
            selected.insert(artist.id, (priority, target, record));
        }
    }
    let cached = if again || matched_artists.is_empty() {
        BTreeMap::new()
    } else {
        aede_core::missing::discographies(catalog, held, |id| matched_artists.contains(&id))
    };
    selected
        .into_iter()
        .filter(|(id, _)| matched_artists.contains(id))
        .filter_map(|(id, (_, target, selected))| {
            let complete = cached.get(&id).is_some_and(|cached| {
                selected.key == cached.key
                    || aede_core::places::same_artist_identity(selected, cached)
            });
            (!complete).then_some(target)
        })
        .collect()
}

/// How many artists a `--discography` pass would browse, if it ran now.
pub fn waiting(catalog: &Catalog, held: &sources::Sources) -> usize {
    targets(catalog, held, &[], &super::fetch::EVERYTHING, false).len()
}

// --------------------------------------------------------------------------
// The report
// --------------------------------------------------------------------------

pub use aede_core::missing::{Absent, absent, absent_for};

/// Personal exclusions used by the trusted CLI's legacy local owner.
pub(super) fn local_asides(user: &aede_core::user::UserData) -> Vec<aede_core::user::SetAside> {
    user.set_aside
        .iter()
        .filter(|aside| aside.owner == aede_core::user::LOCAL_USER)
        .cloned()
        .collect()
}

/// The `missing` command: the records your artists made and you do not have.
pub fn missing(args: &crate::args::Args) -> Res {
    if args.has("list") && args.has("forget") {
        return Err("--list and --forget ask for different missing-album operations".into());
    }
    if args.has("remove") && !args.has("forget") {
        return Err(
            "--remove puts an album back with --forget: aede missing --forget --remove \"<title>\""
                .into(),
        );
    }
    if (args.has("list") || args.has("forget"))
        && let Some(option) = ["limit", "offset", "all"]
            .into_iter()
            .find(|option| args.has(option))
    {
        return Err(format!(
            "--{option} applies to the missing-album report, not listing or changing set-aside decisions"
        )
        .into());
    }
    let user_path = aede_core::user::user_path(&super::data_dir(args));
    let mut user = aede_core::user::load(&user_path)?.unwrap_or_default();
    if args.has("remove") {
        return restore_aside(args, &mut user, &user_path);
    }
    if args.has("list") {
        let directory = super::data_dir(args);
        let catalog =
            aede_core::store::load_catalog_only(&aede_core::store::catalog_path(&directory))?
                .unwrap_or_default();
        let held = super::sources_held(args)?;
        return listed(&catalog, &held, &user, &super::fetch::names_given(args));
    }

    let catalog = super::load_catalog(args, aede_core::store::load_catalog_only)?;
    let held = super::sources_held(args)?;
    if args.has("forget") {
        return set_aside(args, &catalog, &held, &mut user, &user_path);
    }
    let wanted = super::fetch::names_given(args);

    // "Hold nothing back", the same word as on every other listing, and here
    // it lifts everything this report holds back at once: the row limit, the
    // studio-album filter, and what the reader set aside. Three things, one
    // intent — *show me all of what the fetch brought back* — and a separate
    // option for each would be three words to learn for one question.
    let everything = args.has("all");
    let window = args.window(50)?;

    if !aede_core::missing::has_browsed_discography(&catalog, &held) {
        println!("{}", ui::section("Missing"));
        // Nothing browsed is not an empty shelf, and a reader who cannot tell
        // which will conclude the wrong one — the same distinction `sources`
        // draws when nothing has been fetched at all.
        println!(
            "  {}",
            ui::dim(
                "no discography has been fetched for an artist with a local album: \
                 aede fetch --discography asks for one"
            )
        );
        return Ok(());
    }

    let aside = local_asides(&user);
    let all = absent(&catalog, &held, &aside, everything);
    let rows: Vec<&Absent> = all.iter().filter(|a| matches(a, &wanted)).collect();
    // What the ordinary run is leaving out, counted over the rows this run is
    // about rather than over the whole layer: a reader who typed a name is owed
    // the number for that name. Derived from the same walk that produces the
    // table, so the note and the list cannot disagree.
    let held_back = match everything {
        true => Vec::new(),
        false => absent(&catalog, &held, &aside, true)
            .into_iter()
            .filter(|a| a.held_back.is_some() && matches(a, &wanted))
            .collect(),
    };

    println!("{}", ui::section("Missing"));
    if rows.is_empty() {
        println!(
            "  {}",
            ui::dim(match (wanted.is_empty(), everything) {
                (true, true) => "no missing releases in the discographies fetched so far",
                (true, false) => "no missing studio albums in the discographies fetched so far",
                (false, _) => "no matching missing releases in the discographies fetched so far",
            })
        );
        left_out(&held_back, everything);
        return Ok(());
    }

    // The last column exists only when there is something to put in it: a blank
    // column on every ordinary run is a question the reader has to ask and
    // answer for themselves.
    let mut headings = vec!["Artist", "Album", "Year"];
    if everything {
        headings.push("Left out");
    }
    let mut table = crate::ui::Table::new(&headings).limit(1, 46);
    let total = rows.len();
    for row in rows.iter().skip(window.offset).take(window.limit) {
        let mut cells = vec![
            ui::literal(&row.artist),
            ui::literal(&row.known.title),
            ui::literal(row.known.year().unwrap_or("")),
        ];
        if everything {
            cells.push(ui::literal(row.held_back.as_deref().unwrap_or("")));
        }
        table.push(cells);
    }
    print!("{}", table.render());
    println!(
        "  {}",
        ui::plural(
            total,
            match everything {
                true => "record",
                false => "studio album",
            }
        )
    );
    super::announce_window(window, total, "record");
    left_out(&held_back, everything);
    Ok(())
}

/// `true` when a row answers to one of the words the reader typed.
fn matches(row: &Absent, wanted: &[String]) -> bool {
    super::fetch::reaches(wanted, &[&row.artist, &row.known.title])
}

/// Says what this run held back, how much of it, and how to see it.
///
/// **A filter the reader cannot see is a trap, and one they cannot turn off is
/// only half an answer.** The count is of the rows *this* run held back, so it
/// falls with the name typed and cannot drift from the table above it; the way
/// to see them is named in the same breath, because a report that says "some
/// records are not shown" and stops there has told the reader they are missing
/// something and left them no move.
///
/// The two reasons are named separately even though `--all` lifts both: one is
/// this program's editorial decision about what a wish list is for, the other
/// is a decision the reader took themselves, and only the second has a listing
/// of its own to undo it from.
fn left_out(rows: &[Absent], everything: bool) {
    if everything {
        println!(
            "  {}",
            ui::dim(
                "nothing held back: everything the discography pass brought back, \
                 and the last column is what MusicBrainz calls each one"
            )
        );
        return;
    }
    if rows.is_empty() {
        // Still stated with nothing to state it about: it is the shape of the
        // report rather than an incident, and a reader who is not told will
        // read the list as everything MusicBrainz knows.
        println!(
            "  {}",
            ui::dim("singles, live records and compilations are left out")
        );
        return;
    }
    println!(
        "  {}",
        ui::dim(&format!(
            "{} left out — --all lists them here, with the reason for each: \
             singles, live records, compilations, demos, and anything you set aside",
            ui::plural(rows.len(), "record")
        ))
    );
    let aside = rows.iter().filter(|row| row.set_aside).count();
    if aside > 0 {
        println!(
            "  {}",
            ui::dim(&format!(
                "{} among them you set aside yourself — --list shows those on their own",
                ui::plural(aside, "record")
            ))
        );
    }
}

/// The artists credited with a set-aside record, as the stored discographies say.
///
/// Not kept on the record itself: a set-aside is keyed on the release group,
/// which is globally unique, so no artist is needed to tell two apart. But a
/// listing that shows only titles is a listing nobody can act on, and the
/// answer is already in the layer — derived at the moment of reading, like
/// everything else here, so it cannot go stale.
///
/// Empty when the discography that named it has since been forgotten: the row
/// is still shown, because a decision the reader took must not disappear
/// because a fetch was undone.
fn whose(catalog: &Catalog, held: &sources::Sources, release_group: &str) -> Vec<String> {
    let mut artists = std::collections::BTreeSet::new();
    for record in &held.records {
        if record.source != sources::MUSICBRAINZ {
            continue;
        }
        let Facts::Artist(facts) = &record.facts else {
            continue;
        };
        if !facts
            .discography
            .iter()
            .any(|k| musicbrainz::same_id(&k.mbid, release_group))
        {
            continue;
        }
        // The catalog's spelling when it holds the artist, the layer's key
        // otherwise — a name is better than nothing, and this row exists to
        // be recognised.
        artists.insert(
            record
                .entity()
                .resolve(catalog)
                .and_then(|id| catalog.artist(id))
                .map(|artist| artist.name.clone())
                .unwrap_or_else(|| record.key.clone()),
        );
    }
    artists.into_iter().collect()
}

fn matches_decision(wanted: &[String], group: &str, names: &[&str]) -> bool {
    match wanted {
        [id] if musicbrainz::valid_id(id.trim()) => musicbrainz::same_id(group, id.trim()),
        _ => super::fetch::reaches(wanted, names),
    }
}

/// Restore the saved decision even when its album is no longer in the report.
fn restore_aside(
    args: &crate::args::Args,
    user: &mut aede_core::user::UserData,
    path: &std::path::Path,
) -> Res {
    let wanted = &args.positionals;
    if wanted.iter().all(|name| name.trim().is_empty()) {
        return Err("name the album to restore: aede missing --forget --remove \"<title>\"".into());
    }
    let found: std::collections::BTreeMap<_, _> = user
        .set_aside
        .iter()
        .filter(|aside| aside.owner == aede_core::user::LOCAL_USER)
        .filter(|aside| matches_decision(wanted, &aside.release_group, &[&aside.title]))
        .map(|aside| (musicbrainz::id_key(&aside.release_group), aside))
        .collect();
    let Some((_, decision)) = found.first_key_value() else {
        println!("{}", ui::section("Missing"));
        println!("  {}", ui::dim("nothing set aside answers to that"));
        return Ok(());
    };
    if found.len() > 1 {
        let choices: Vec<_> = found
            .values()
            .map(|aside| {
                format!(
                    "{} ({})",
                    ui::literal(&aside.title),
                    ui::literal(&aside.release_group)
                )
            })
            .collect();
        return Err(format!(
            "several set-aside albums match; give one MusicBrainz release-group UUID:\n  {}",
            choices.join("\n  ")
        )
        .into());
    }
    let group = decision.release_group.clone();
    let title = decision.title.clone();
    user.set_aside.retain(|aside| {
        aside.owner != aede_core::user::LOCAL_USER
            || !musicbrainz::same_id(&aside.release_group, &group)
    });
    aede_core::user::save(user, path)?;
    println!("{}", ui::section("Missing"));
    println!("  {} {}", ui::green("→"), ui::literal(&title));
    println!("  {}", ui::dim("set-aside decision removed"));
    Ok(())
}

/// `aede missing --forget <text>`: take a record off the report.
fn set_aside(
    args: &crate::args::Args,
    catalog: &Catalog,
    held: &sources::Sources,
    user: &mut aede_core::user::UserData,
    path: &std::path::Path,
) -> Res {
    let wanted = &args.positionals;
    if wanted.iter().all(|name| name.trim().is_empty()) {
        return Err("name the album to set aside: aede missing --forget \"<title>\"".into());
    }
    let aside = local_asides(user);
    let all = absent(catalog, held, &aside, true);
    let mut groups = std::collections::BTreeSet::new();
    let found: Vec<&Absent> = all
        .iter()
        .filter(|row| {
            row.known.is_studio_album()
                && matches_decision(wanted, &row.known.mbid, &[&row.artist, &row.known.title])
        })
        .filter(|a| groups.insert(musicbrainz::id_key(&a.known.mbid)))
        .collect();
    match found.len() {
        0 => Err("nothing missing answers to that".into()),
        // Several equally good answers are refused rather than arbitrated —
        // the rule `best_match` and `find_releases` both follow. Setting aside
        // the wrong record is a decision nobody would see being taken.
        n if n > 1 => {
            let names: Vec<String> = found
                .iter()
                .map(|row| {
                    format!(
                        "{} — {} ({})",
                        ui::literal(&row.artist),
                        ui::literal(&row.known.title),
                        ui::literal(&row.known.mbid)
                    )
                })
                .collect();
            Err(format!(
                "several records answer to that, so none was set aside; give one MusicBrainz release-group UUID:\n  {}",
                names.join("\n  ")
            )
            .into())
        }
        _ => {
            let one = found[0];
            if one.set_aside {
                println!("  {}", ui::dim("this album is already set aside"));
                return Ok(());
            }
            user.set_aside.push(aede_core::user::SetAside {
                owner: aede_core::user::LOCAL_USER.to_string(),
                release_group: one.known.mbid.clone(),
                title: one.known.title.clone(),
                created_at: aede_core::clock::now_seconds(),
            });
            aede_core::user::save(user, path)?;
            println!("{}", ui::section("Missing"));
            println!(
                "  {} {} — {}",
                ui::green("→"),
                ui::literal(&one.artist),
                ui::literal(&one.known.title)
            );
            println!(
                "  {}",
                ui::dim(
                    "set aside; --forget --remove puts it back. What MusicBrainz \
                     says is untouched — only what you are shown changed"
                )
            );
            Ok(())
        }
    }
}

/// The set-aside decisions a run is about, each with its credited artists.
///
/// The names typed used to be **swallowed**: `aede missing "MIKA" --list`
/// listed every decision on file and said nothing about the word. The fourth
/// time a command in this program has quietly dropped its argument, and the
/// reason it keeps happening is that each listing wrote its own matching. This
/// one uses the same selector as the set-aside action.
///
/// Split out of [`listed`] so the narrowing can be tested without reading what
/// was printed: a filter is a claim about which rows survive, and that is the
/// part worth pinning down.
fn aside_rows<'a>(
    catalog: &Catalog,
    held: &sources::Sources,
    user: &'a aede_core::user::UserData,
    wanted: &[String],
) -> Vec<(&'a aede_core::user::SetAside, String)> {
    user.set_aside
        .iter()
        .filter(|aside| aside.owner == aede_core::user::LOCAL_USER)
        .filter_map(|aside| {
            let artists = whose(catalog, held, &aside.release_group);
            let candidates: Vec<_> = std::iter::once(aside.title.as_str())
                .chain(artists.iter().map(String::as_str))
                .collect();
            matches_decision(wanted, &aside.release_group, &candidates)
                .then(|| (aside, artists.join(", ")))
        })
        .collect()
}

/// `aede missing --list`: the decisions taken, so they can be undone.
fn listed(
    catalog: &Catalog,
    held: &sources::Sources,
    user: &aede_core::user::UserData,
    wanted: &[String],
) -> Res {
    println!("{}", ui::section("Set aside"));
    let total = user
        .set_aside
        .iter()
        .filter(|aside| aside.owner == aede_core::user::LOCAL_USER)
        .count();
    if total == 0 {
        println!("  {}", ui::dim("nothing has been set aside"));
        return Ok(());
    }

    let rows = aside_rows(catalog, held, user, wanted);
    if rows.is_empty() {
        println!(
            "  {}",
            ui::dim(&ui::literal(&format!(
                "nothing set aside matches {} — {} in all",
                wanted.join(", "),
                ui::plural(total, "record")
            )))
        );
        return Ok(());
    }

    // The artist was missing from this table, and "Sweet Dreams" on its own
    // tells a reader nothing about whose decision they are looking at. It is
    // not stored on the record — a set-aside is keyed on the release group,
    // which is globally unique — so it is resolved from the discographies
    // that named it, the way everything else here is derived rather than kept.
    let mut table = crate::ui::Table::new(&["Artist", "Album", "Identifier"]).limit(1, 40);
    for (aside, artist) in &rows {
        let identifier = if musicbrainz::valid_id(&aside.release_group) {
            format!(
                "https://musicbrainz.org/release-group/{}",
                aside.release_group
            )
        } else {
            ui::literal(&aside.release_group)
        };
        table.push(vec![
            ui::literal(artist),
            ui::literal(&aside.title),
            identifier,
        ]);
    }
    print!("{}", table.render());
    println!(
        "  {}",
        ui::dim("aede missing --forget --remove \"<title or UUID>\" removes a decision")
    );
    Ok(())
}

#[cfg(test)]
#[path = "discography_tests.rs"]
mod tests;
