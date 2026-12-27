//! Coverage of externally sourced recording, work and edition credits.

use std::path::Path;

use aede_core::credit_coverage::{
    self, CreditCounts, CreditStatus, EditionCreditCoverage, RecordingCreditCoverage,
};
use aede_core::json::Json;
use aede_core::model::{Catalog, EntityKind, Id, Release};
use aede_core::musicbrainz::same_id;
use aede_core::store;
use aede_core::text::SearchText;
use aede_core::user::EntityRef;

use super::{Res, announce_window, load_catalog, navigation::shell_arg, sources_held};
use crate::args::{Args, Window};
use crate::ui::{self, Align, Table};

fn counts_json(counts: &CreditCounts) -> Json {
    let mut object = Json::obj();
    object.set("total", (counts.total as u64).into());
    object.set("credited", (counts.credited as u64).into());
    object.set("empty", (counts.empty as u64).into());
    object.set("waiting", (counts.waiting as u64).into());
    object.set("untrusted", (counts.untrusted as u64).into());
    object.set("unidentified", (counts.unidentified as u64).into());
    object
}

#[derive(Default)]
struct EditionCounts {
    lookup: CreditCounts,
    with_manual_credits: usize,
}

impl EditionCounts {
    fn json(&self) -> Json {
        let mut result = counts_json(&self.lookup);
        result.set(
            "identified",
            ((self.lookup.total - self.lookup.unidentified) as u64).into(),
        );
        result.set(
            "queried",
            ((self.lookup.credited + self.lookup.empty) as u64).into(),
        );
        result.set(
            "with_manual_credits",
            (self.with_manual_credits as u64).into(),
        );
        result
    }
}

fn edition_counts(rows: &[EditionCreditCoverage]) -> EditionCounts {
    let mut result = EditionCounts::default();
    for row in rows {
        result.lookup.add(row.status);
        result.with_manual_credits += usize::from(row.manual_credits > 0);
    }
    result
}

fn counts(rows: impl IntoIterator<Item = CreditStatus>) -> CreditCounts {
    let mut result = CreditCounts::default();
    for status in rows {
        result.add(status);
    }
    result
}

fn file_for_recording<'a>(
    catalog: &'a Catalog,
    release: &Release,
    recording_id: Id,
) -> Option<&'a str> {
    release
        .track_ids
        .iter()
        .filter_map(|&id| catalog.track(id))
        .find(|track| track.recording_id == recording_id)
        .and_then(|track| catalog.file(track.file_id))
        .map(|file| file.path.as_str())
}

fn matching_albums<'a>(
    catalog: &'a Catalog,
    query: &str,
    wanted: &SearchText<'_>,
) -> Vec<&'a Release> {
    let query = query.trim();
    if let Some(reference) = EntityRef::parse_token(query).filter(|r| r.kind == EntityKind::Release)
        && let Some(release) = reference
            .resolve(catalog)
            .and_then(|id| catalog.release(id))
    {
        return vec![release];
    }

    let by_id: Vec<_> = catalog
        .releases
        .iter()
        .filter(|release| release.mbid.as_deref().is_some_and(|id| same_id(id, query)))
        .collect();
    if !by_id.is_empty() {
        return by_id;
    }

    let canonical_path = super::canonical(Path::new(query));
    let by_folder: Vec<_> = catalog
        .releases
        .iter()
        .filter(|release| Path::new(&release.folder) == canonical_path)
        .collect();
    if !by_folder.is_empty() {
        return by_folder;
    }
    catalog
        .releases
        .iter()
        .filter(|release| wanted.occurs_in(&release.title))
        .collect()
}

/// Summarize the whole catalog, or inspect separate scopes in matching albums.
pub fn show_credits(args: &Args) -> Res {
    let catalog = load_catalog(args, store::load_catalog_only)?;
    let sources = sources_held(args)?;
    let coverage = credit_coverage::recordings(&catalog, &sources);
    let editions = credit_coverage::editions(&catalog, &sources);
    let query = args.positionals.join(" ");
    if let Some(wanted) = SearchText::new(&query) {
        let albums = matching_albums(&catalog, &query, &wanted);
        if albums.is_empty() {
            return Err(format!("no album matches \"{}\"", ui::literal(&query)).into());
        }
        let window = args.window(usize::MAX)?;
        if args.has("json") {
            println!(
                "{}",
                Json::Arr(
                    albums
                        .iter()
                        .map(|album| album_json(
                            &catalog,
                            album,
                            &coverage,
                            &editions,
                            Some(window)
                        ))
                        .collect()
                )
                .to_string_pretty()
            );
            return Ok(());
        }
        for album in albums {
            show_album(&catalog, album, &coverage, &editions, window);
        }
        return Ok(());
    }

    let window = args.window(25)?;
    if args.has("json") {
        println!(
            "{}",
            summary_json(&catalog, &coverage, &editions, window).to_string_pretty()
        );
        return Ok(());
    }
    let overall = counts(coverage.iter().map(|row| row.status));
    let overall_editions = edition_counts(&editions);
    println!("{}", ui::section("MusicBrainz credit coverage"));
    println!(
        "  {} recordings · {} credited · {} queried empty · {} waiting · {} untrusted · {} without ID",
        overall.total,
        overall.credited,
        overall.empty,
        overall.waiting,
        overall.untrusted,
        overall.unidentified
    );
    println!(
        "  {} editions · {} identified · {} queried · {} credited · {} queried empty · {} waiting · {} untrusted · {} without ID · {} with manual credits",
        overall_editions.lookup.total,
        overall_editions.lookup.total - overall_editions.lookup.unidentified,
        overall_editions.lookup.credited + overall_editions.lookup.empty,
        overall_editions.lookup.credited,
        overall_editions.lookup.empty,
        overall_editions.lookup.waiting,
        overall_editions.lookup.untrusted,
        overall_editions.lookup.unidentified,
        overall_editions.with_manual_credits,
    );
    let mut table = Table::new(&[
        "Album",
        "Total",
        "With",
        "Empty",
        "Waiting",
        "Untrusted",
        "No ID",
        "Edition",
        "Manual",
    ])
    .align(1, Align::Right)
    .align(2, Align::Right)
    .align(3, Align::Right)
    .align(4, Align::Right)
    .align(5, Align::Right)
    .align(6, Align::Right)
    .align(8, Align::Right);
    for release in catalog
        .releases
        .iter()
        .skip(window.offset)
        .take(window.limit)
    {
        let tally = counts(
            credit_coverage::recordings_on_release(&catalog, release, &coverage)
                .map(|row| row.status),
        );
        let edition = editions.get(release.id as usize);
        table.push(vec![
            ui::literal(&release.title),
            tally.total.to_string(),
            tally.credited.to_string(),
            tally.empty.to_string(),
            tally.waiting.to_string(),
            tally.untrusted.to_string(),
            tally.unidentified.to_string(),
            edition.map_or("—", |row| row.status.as_str()).to_string(),
            edition.map_or(0, |row| row.manual_credits).to_string(),
        ]);
    }
    print!("{}", table.render());
    announce_window(window, catalog.releases.len(), "album");
    println!(
        "  {}",
        ui::dim("aede credits \"<album>\" shows each recording and a targeted fetch command")
    );
    Ok(())
}

fn show_album(
    catalog: &Catalog,
    release: &Release,
    coverage: &[RecordingCreditCoverage],
    editions: &[EditionCreditCoverage],
    window: Window,
) {
    let rows: Vec<_> = credit_coverage::recordings_on_release(catalog, release, coverage).collect();
    let tally = counts(rows.iter().map(|row| row.status));
    let edition = editions.get(release.id as usize);
    println!("{}", ui::section(&ui::literal(&release.title)));
    println!("  {}", ui::dim(&ui::literal(&release.folder)));
    println!(
        "  {} recordings · {} credited · {} queried empty · {} waiting · {} untrusted · {} without ID",
        tally.total,
        tally.credited,
        tally.empty,
        tally.waiting,
        tally.untrusted,
        tally.unidentified
    );
    if let Some(edition) = edition {
        println!(
            "  Edition: {} · {} source credits · {} manual credits",
            edition.status.as_str(),
            edition.edition_credits,
            edition.manual_credits,
        );
    }
    let mut table = Table::new(&["Recording", "Status", "Direct", "Work", "File"])
        .align(2, Align::Right)
        .align(3, Align::Right)
        .limit(4, 36);
    for row in rows.iter().skip(window.offset).take(window.limit) {
        let title = catalog
            .recording(row.recording_id)
            .map_or("—", |r| r.title.as_str());
        table.push(vec![
            ui::literal(title),
            row.status.as_str().to_string(),
            row.recording_credits.to_string(),
            row.work_credits.to_string(),
            file_for_recording(catalog, release, row.recording_id)
                .and_then(|path| Path::new(path).file_name())
                .map_or_else(
                    || "—".to_string(),
                    |name| ui::literal(&name.to_string_lossy()),
                ),
        ]);
    }
    print!("{}", table.render());
    announce_window(window, rows.len(), "recording");
    if (tally.waiting > 0 || edition.is_some_and(|row| row.status == CreditStatus::Waiting))
        && let Some(reference) = EntityRef::of(catalog, EntityKind::Release, release.id)
    {
        println!(
            "  {}",
            ui::dim(&format!(
                "Fetch waiting recording or edition credits: aede fetch --credits --credit-ref {}",
                ui::literal(&shell_arg(&reference.to_token()))
            ))
        );
    }
    if tally.untrusted > 0 || edition.is_some_and(|row| row.status == CreditStatus::Untrusted) {
        println!(
            "  {}",
            ui::dim("Inspect pending or rejected source identities: aede review --all")
        );
    }
    if tally.unidentified > 0 {
        println!(
            "  {}",
            ui::dim("Recordings without a MusicBrainz ID cannot be fetched by --credits")
        );
    }
    if edition.is_some_and(|row| row.status == CreditStatus::Unidentified) {
        println!(
            "  {}",
            ui::dim(
                "An edition without a MusicBrainz ID cannot be fetched by --credits; manual corrections remain separate"
            )
        );
    }
}

fn album_json(
    catalog: &Catalog,
    release: &Release,
    coverage: &[RecordingCreditCoverage],
    editions: &[EditionCreditCoverage],
    detail_window: Option<Window>,
) -> Json {
    let rows: Vec<_> = credit_coverage::recordings_on_release(catalog, release, coverage).collect();
    let tally = counts(rows.iter().map(|row| row.status));
    let mut result = Json::obj();
    result.set("album", release.title.clone().into());
    result.set("folder", release.folder.clone().into());
    result.set("musicbrainz_id", release.mbid.clone().into());
    result.set("coverage", counts_json(&tally));
    if let Some(edition) = editions.get(release.id as usize) {
        let mut object = Json::obj();
        object.set("status", edition.status.as_str().into());
        object.set("edition_credits", (edition.edition_credits as u64).into());
        object.set("manual_credits", (edition.manual_credits as u64).into());
        result.set("edition", object);
    }
    if let Some(window) = detail_window {
        result.set(
            "recordings",
            Json::Arr(
                rows.into_iter()
                    .skip(window.offset)
                    .take(window.limit)
                    .filter_map(|row| {
                        let recording = catalog.recording(row.recording_id)?;
                        let mut item = Json::obj();
                        item.set("title", recording.title.clone().into());
                        item.set("musicbrainz_id", recording.mbid.clone().into());
                        item.set("status", row.status.as_str().into());
                        item.set(
                            "file",
                            file_for_recording(catalog, release, row.recording_id)
                                .map(str::to_string)
                                .into(),
                        );
                        item.set("recording_credits", (row.recording_credits as u64).into());
                        item.set("work_credits", (row.work_credits as u64).into());
                        Some(item)
                    })
                    .collect(),
            ),
        );
    }
    result
}

fn summary_json(
    catalog: &Catalog,
    coverage: &[RecordingCreditCoverage],
    editions: &[EditionCreditCoverage],
    window: Window,
) -> Json {
    let mut result = Json::obj();
    result.set(
        "recordings",
        counts_json(&counts(coverage.iter().map(|row| row.status))),
    );
    result.set("editions", edition_counts(editions).json());
    result.set(
        "albums",
        Json::Arr(
            catalog
                .releases
                .iter()
                .skip(window.offset)
                .take(window.limit)
                .map(|release| album_json(catalog, release, coverage, editions, None))
                .collect(),
        ),
    );
    result
}

#[cfg(test)]
#[path = "credits_tests.rs"]
mod tests;
