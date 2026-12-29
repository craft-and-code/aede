//! The `genre` and `label` commands: one page per facet.
//!
//! A genre and a label are entities of the model like any other, with their own
//! rows and their own links — but until now the only way to reach them was the
//! plural listing, which counts them without ever letting you look inside one.
//! A count you cannot open is a dead end, and the interface that comes at M2
//! will want exactly this page behind every genre it displays.
//!
//! Both pages have the same shape, because the two answer the same question in
//! two vocabularies: what is in here, and who is in it. The tracks they gather
//! are a **selection**, so `--csv` and `--m3u` apply to them as they do to an
//! album or an artist.

use std::collections::{BTreeMap, BTreeSet};

use aede_core::model::{Catalog, EntityKind, Id, TitleMatch, is_performing_role};
use aede_core::sources::{self, LabelIdentityResolution};
use aede_core::text;

use super::{Res, announce_window, data_dir, load, selection_output, totals};
use crate::args::Args;
use crate::ui::{self, Align, Table};

/// Rows shown before the page starts filling the terminal.
const DEFAULT_LIMIT: usize = 50;

pub fn show_genre(args: &Args) -> Res {
    let window = args.window(DEFAULT_LIMIT)?;
    let catalog = load(args)?;
    let name = args.positionals.join(" ");
    if name.trim().is_empty() {
        return Err("give a genre: aede genre metal".into());
    }

    let (found, kind) = catalog.find_genres(&name);
    if found.is_empty() {
        return Err(
            format!("no genre matches \"{name}\".\nRun \"aede genres\" for the list.").into(),
        );
    }
    // Several genres can match — "metal" reaches "Black Metal" and "Doom
    // Metal" — and the page then covers all of them rather than picking one.
    let ids: Vec<Id> = found.iter().map(|g| g.id).collect();
    let names: Vec<String> = found.iter().map(|g| g.name.clone()).collect();

    let tracks = members_from(&ids, |id| catalog.tracks_of_genre(id));

    let first = window.offset.min(tracks.len());
    let last = first.saturating_add(window.limit).min(tracks.len());
    if let Some(result) = selection_output(&catalog, &tracks[first..last], args) {
        return result;
    }

    println!("{}", ui::section(&ui::literal(&names.join(", "))));
    announce_match(kind, &name, &names, "genre");
    super::print_track_totals(&catalog, &tracks);

    let releases = members_from(&ids, |id| catalog.releases_of_genre(id));
    print_albums(&catalog, &releases, args)?;
    print_artists(&catalog, &tracks, args)?;
    for &id in &ids {
        super::panel_for(args, &catalog, aede_core::model::EntityKind::Genre, id);
    }
    Ok(())
}

pub fn show_label(args: &Args) -> Res {
    let window = args.window(DEFAULT_LIMIT)?;
    let catalog = load(args)?;
    let name = args.positionals.join(" ");
    if name.trim().is_empty() {
        return Err("give a label: aede label \"Blue Note\"".into());
    }

    let (found, kind) = catalog.find_labels(&name);
    if found.is_empty() {
        return Err(
            format!("no label matches \"{name}\".\nRun \"aede labels\" for the list.").into(),
        );
    }
    let ids: Vec<Id> = found.iter().map(|l| l.id).collect();
    let names: Vec<String> = found.iter().map(|l| l.name.clone()).collect();

    if args.has("online") && args.has("offline") {
        return Err("choose --online or --offline, not both".into());
    }
    if args.has("online") {
        if ids.len() != 1 {
            return Err("--online needs one label; give a more precise name".into());
        }
        if ["csv", "json", "m3u", "output"]
            .iter()
            .any(|option| args.has(option))
        {
            return Err("--online displays a sourced profile on the label page; use it without an export option".into());
        }
    }

    let tracks = members_from(&ids, |id| catalog.tracks_of_label(id));
    let mut releases: Vec<Id> = Vec::new();
    for &id in &ids {
        releases.extend(catalog.releases_of_label(id));
    }
    releases.sort_unstable();
    releases.dedup();

    let first = window.offset.min(tracks.len());
    let last = first.saturating_add(window.limit).min(tracks.len());
    if let Some(result) = selection_output(&catalog, &tracks[first..last], args) {
        return result;
    }

    println!("{}", ui::section(&ui::literal(&names.join(", "))));
    announce_match(kind, &name, &names, "label");
    let path = sources::sources_path(&data_dir(args));
    let mut held = sources::load_all(&path)?.unwrap_or_default();
    let mut refresh_failed = false;
    if crate::checks_label_online("label", args)
        && ids.len() == 1
        && let Err(error) =
            super::discogs::refresh_online(&catalog, ids[0], &mut held, &path, args.has("online"))
    {
        refresh_failed = true;
        eprintln!("  {} Discogs check: {error}", ui::yellow("!"));
    }
    for &id in &ids {
        if let Some(identity) = held.label_identity(&catalog, id) {
            print_label_identity(&identity);
        }
    }
    super::print_track_totals(&catalog, &tracks);
    print_albums(&catalog, &releases, args)?;
    print_artists(&catalog, &tracks, args)?;
    for &id in &ids {
        super::sources::panel_for_held(
            &catalog,
            aede_core::model::EntityKind::Label,
            id,
            &held,
            refresh_failed,
        );
    }
    let mut navigation = super::navigation::Navigation::default();
    // The current page may cover several partial matches; one exact command
    // per matched label keeps each resulting catalogue independently reachable.
    for label in &found {
        let query = format!("label:={}", super::quoted_query_value(&label.name));
        navigation.add(
            "Filtered albums",
            format!(
                "aede albums --query={}",
                super::navigation::shell_arg(&query)
            ),
        );
    }
    for &release_id in &releases {
        navigation.entity(
            &catalog,
            "Edition",
            aede_core::model::EntityKind::Release,
            release_id,
        );
    }
    for (artist_id, _) in tracks_per_artist(&catalog, &tracks) {
        navigation.entity(
            &catalog,
            "Artist",
            aede_core::model::EntityKind::Artist,
            artist_id,
        );
    }
    navigation.print();
    Ok(())
}

fn members_from(ids: &[Id], members_of: impl Fn(Id) -> Vec<Id>) -> Vec<Id> {
    let mut members: Vec<Id> = ids.iter().copied().flat_map(members_of).collect();
    members.sort_unstable();
    members.dedup();
    members
}

fn print_label_identity(identity: &LabelIdentityResolution) {
    let line = match identity {
        LabelIdentityResolution::Local { mbid } => {
            format!("MusicBrainz label: {mbid} · local tag")
        }
        LabelIdentityResolution::Confirmed {
            mbid,
            source,
            fetched_at,
        } => format!(
            "MusicBrainz label: {mbid} · confirmed by {source} · {}",
            ui::since(*fetched_at)
        ),
        LabelIdentityResolution::Agrees {
            mbid,
            source,
            fetched_at,
        } => format!(
            "MusicBrainz label: {mbid} · local tag agrees with {source} · {}",
            ui::since(*fetched_at)
        ),
        LabelIdentityResolution::Suggested {
            mbid,
            source,
            confidence,
            fetched_at,
        } => {
            let score = match confidence {
                sources::Confidence::Matched(score) => format!("{score}%"),
                sources::Confidence::Identified => "identified".into(),
            };
            format!(
                "proposed MusicBrainz label: {mbid} · {source} {score} · {} · not applied",
                ui::since(*fetched_at)
            )
        }
        LabelIdentityResolution::Conflict {
            local_mbid,
            sourced_mbid,
            source,
            fetched_at,
        } => format!(
            "identity conflict: local {local_mbid} · {source} {sourced_mbid} · {} · not resolved",
            ui::since(*fetched_at)
        ),
        LabelIdentityResolution::Accepted {
            mbid,
            local_mbid,
            source,
            reviewed_at,
            ..
        } => {
            let conflict = local_mbid
                .as_deref()
                .filter(|local| *local != mbid)
                .map(|local| format!(" · local tag remains {local}"))
                .unwrap_or_default();
            format!(
                "MusicBrainz label: {mbid} · accepted from {source}{conflict} · {}",
                ui::since(*reviewed_at)
            )
        }
        LabelIdentityResolution::Rejected {
            local_mbid,
            sourced_mbid,
            source,
            reviewed_at,
        } => {
            let kept = local_mbid
                .as_deref()
                .map(|local| format!("; kept local {local}"))
                .unwrap_or_default();
            format!(
                "rejected {source} identity {sourced_mbid}{kept} · {}",
                ui::since(*reviewed_at)
            )
        }
    };
    println!("  {}", ui::dim(&ui::literal(&line)));
}

/// Says what the page ended up covering, when the heading does not say it
/// already.
///
/// `aede label earache` printed *no label is called "earache"* directly above a
/// heading reading **Earache Records**: a denial and its own refutation, one
/// line apart, while `aede albums --label earache` narrowed on the same text
/// without a word. The note was reporting the mechanism — exact lookup failed,
/// substring lookup ran — where the user asked a question that was answered.
///
/// One name needs no gloss: the heading shows the real name, and that any
/// widening happened is visible in the difference. Several do, because the
/// heading then joins them with a comma and reads as a single name.
fn announce_match(kind: TitleMatch, typed: &str, names: &[String], what: &str) {
    if let Some(line) = match_note(kind, typed, names, what) {
        println!("  {}", ui::dim(&ui::literal(&line)));
    }
}

/// The note itself, so what it says can be asserted rather than eyeballed.
fn match_note(kind: TitleMatch, typed: &str, names: &[String], what: &str) -> Option<String> {
    if kind == TitleMatch::Exact || names.len() < 2 {
        return None;
    }
    Some(format!(
        "\"{typed}\" matches {}; this page covers them all",
        ui::plural(names.len(), what)
    ))
}

fn print_albums(catalog: &Catalog, releases: &[Id], args: &Args) -> Res {
    if releases.is_empty() {
        return Ok(());
    }
    let window = args.window(DEFAULT_LIMIT)?;
    let mut rows: Vec<(&aede_core::model::Release, u64, u64)> = releases
        .iter()
        .filter_map(|&id| catalog.release(id))
        .map(|r| {
            let (duration, size) = totals(catalog, &r.track_ids);
            (r, duration, size)
        })
        .collect();
    rows.sort_by(|a, b| {
        a.0.known_year()
            .unwrap_or(u32::MAX)
            .cmp(&b.0.known_year().unwrap_or(u32::MAX))
            .then_with(|| a.0.title.cmp(&b.0.title))
    });

    println!("{}", ui::section("Albums"));
    let mut t = Table::new(&["Year", "Album", "Artist", "Tracks", "Duration", "Size"])
        .align(3, Align::Right)
        .align(4, Align::Right)
        .align(5, Align::Right)
        .limit(1, 40)
        .limit(2, 30);
    let total = rows.len();
    for (release, duration, size) in rows.into_iter().skip(window.offset).take(window.limit) {
        let artist = super::album_artist_name(catalog, release);
        t.push(vec![
            super::year_label(release.known_year()),
            super::album_booklet_title(catalog, release, &ui::literal(&release.title)),
            artist,
            release.track_ids.len().to_string(),
            text::format_duration(duration),
            text::format_size(size),
        ]);
    }
    print!("{}", t.render());
    announce_window(window, total, "album");
    Ok(())
}

/// How many of these tracks each artist is audible on, most first.
///
/// Performing roles only: a genre is something you *hear*, and counting the
/// lyricist of a track among the artists of a style would be a different claim.
///
/// The count is of **tracks**, so a track counts once however many performing
/// roles the artist holds on it. Counting credits instead reported 57 tracks
/// for a band whose three albums on the label hold 29 — credited both as main
/// artist and as performer on each one, the usual shape of a well-tagged file —
/// a figure the albums table directly above visibly contradicted. Any column
/// headed with a unit counts that unit, not the rows that mention it.
fn tracks_per_artist(catalog: &Catalog, tracks: &[Id]) -> Vec<(Id, usize)> {
    if tracks.is_empty() {
        return Vec::new();
    }
    let selected: BTreeSet<_> = tracks.iter().copied().collect();
    let mut by_artist: BTreeMap<Id, BTreeSet<Id>> = BTreeMap::new();
    for credit in &catalog.credits {
        if matches!(
            credit.entity_kind,
            EntityKind::Track | EntityKind::Recording
        ) && is_performing_role(&credit.role)
            && catalog.artist(credit.artist_id).is_some()
        {
            for id in catalog
                .tracks_for_credit(credit)
                .filter(|id| selected.contains(id))
            {
                by_artist.entry(credit.artist_id).or_default().insert(id);
            }
        }
    }
    let mut rows: Vec<_> = by_artist
        .into_iter()
        .map(|(artist, placements)| (artist, placements.len()))
        .collect();
    rows.sort_by(|a, b| {
        b.1.cmp(&a.1).then_with(|| {
            catalog
                .artist(a.0)
                .map(|x| x.sort_name.as_str())
                .cmp(&catalog.artist(b.0).map(|x| x.sort_name.as_str()))
        })
    });
    rows
}

/// Who is audible here, ranked by how much of it they carry.
fn print_artists(catalog: &Catalog, tracks: &[Id], args: &Args) -> Res {
    let rows = tracks_per_artist(catalog, tracks);
    if rows.is_empty() {
        return Ok(());
    }

    let window = args.window(DEFAULT_LIMIT)?;
    println!("{}", ui::section("Artists"));
    let mut t = Table::new(&["Artist", "Tracks"]).align(1, Align::Right);
    let total = rows.len();
    for (id, count) in rows.into_iter().skip(window.offset).take(window.limit) {
        let Some(artist) = catalog.artist(id) else {
            continue;
        };
        t.push(vec![ui::literal(&artist.name), count.to_string()]);
    }
    print!("{}", t.render());
    announce_window(window, total, "artist");
    Ok(())
}

#[cfg(test)]
#[path = "facet_tests.rs"]
mod tests;
