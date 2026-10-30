//! The `album` command: one page per release.

use aede_core::model::{Catalog, EntityKind, Id, Release, TitleMatch};
use aede_core::sources;
use aede_core::text;

use super::{Res, data_dir, load, role_label, selection_output};
use crate::args::Args;
use crate::ui::{self, Align, Table};
use aede_core::model::{DUPLICATE, OTHER_EDITION};

pub fn show_album(args: &Args) -> Res {
    let catalog = load(args)?;
    let title = args.positionals.join(" ");
    if title.trim().is_empty() {
        return Err("give a title: aede album \"Kind of Blue\"".into());
    }
    let (found, kind) = catalog.find_releases(&title);
    let mut matches: Vec<&Release> = found;
    if matches.is_empty()
        && let Some(hit) = catalog
            .search(&title, 1)
            .first()
            .filter(|h| h.kind == EntityKind::Release)
            .and_then(|h| catalog.release(h.id))
    {
        matches.push(hit);
    }

    if matches.is_empty() {
        // `album` describes one album; the words are joined so that a title can
        // be typed without quotes. Someone naming two of them is after a list,
        // which is what the plural command is for.
        if args.positionals.len() > 1 {
            return Err(format!(
                "no album matches \"{title}\".\n\
                 aede album takes one title; for several, filter the list:\n\
                 \taede albums --csv --artist=\"<name>\"\n\
                 \taede albums --csv --year=1990"
            )
            .into());
        }
        return Err(format!("no album matches \"{title}\"").into());
    }

    let total = matches.len();
    let window = args.window(DEFAULT_LIMIT)?;
    let matches: Vec<&Release> = matches
        .into_iter()
        .skip(window.offset)
        .take(window.limit)
        .collect();

    // A selection covers every album matched, not the first of them.
    let tracks: Vec<Id> = matches.iter().flat_map(|r| r.track_ids.clone()).collect();
    if let Some(result) = selection_output(&catalog, &tracks, args) {
        return result;
    }
    let held = sources::load(&sources::sources_path(&data_dir(args)))?.unwrap_or_default();
    let sourced_credits = held.credit_links(&catalog);
    let edition_credits = held.edition_credit_links(&catalog);
    let parent_works = held.work_parent_links(&catalog);

    if kind == TitleMatch::Partial {
        println!(
            "  {}",
            ui::dim(&format!(
                "no album is titled \"{title}\"; showing the titles containing it"
            ))
        );
    }
    let personal = super::user_data(args, &catalog)?;
    let completed =
        aede_core::listening::completed_albums(&catalog, &personal, aede_core::user::LOCAL_USER);
    for release in &matches {
        let navigation = print_album(
            args,
            &catalog,
            release,
            completed.contains(&release.id),
            &sourced_credits,
            &edition_credits,
            &parent_works,
        );
        super::sources_panel_for(args, &catalog, EntityKind::Release, release.id);
        super::panel_for(args, &catalog, EntityKind::Release, release.id);
        navigation.print();
    }
    if total > matches.len() {
        println!(
            "\n  {}",
            ui::yellow(&format!(
                "{} of {} shown — raise --limit",
                matches.len(),
                total
            ))
        );
    } else if total > 1 {
        println!("\n  {}", ui::dim(&ui::plural(total, "album")));
    }
    Ok(())
}

/// The band as it stood the year this album came out.
///
/// A line-up is a fact about an artist and an album is a fact about a year;
/// this is where the two meet, and it is the whole reason the membership dates
/// are worth fetching. Nothing is stored — the answer is worked out from the
/// source's dates and the album's year each time it is shown, so it cannot go
/// stale the way a copy would.
///
/// Silent unless it has something to say. An album with no year cannot be
/// placed, a compilation has no album artist to ask about, and an artist
/// nobody has fetched has no dates: none of those is a fault, and a page does
/// not fail because a line could not be filled.
fn say_who_was_in_the_band(args: &Args, catalog: &Catalog, release: &Release) {
    let (Some(year), Some(artist_id)) = (release.year, release.album_artist_id) else {
        return;
    };
    let Some(facts) = super::artist_facts_for(args, catalog, artist_id) else {
        return;
    };
    let (placed, undated) = facts.line_up_in(year);
    if placed.is_empty() && undated == 0 {
        return;
    }
    if !placed.is_empty() {
        let mut named: Vec<&str> = placed.iter().map(|m| m.name.as_str()).collect();
        named.sort_unstable();
        println!(
            "  {} {}",
            ui::dim(&format!("line-up in {year}:")),
            ui::literal(&named.join(" · "))
        );
    }
    // The filter is named rather than applied in silence. These are members
    // MusicBrainz holds but does not date well enough to place in a year, and
    // a reader who knows one of them was there should be told why the page
    // disagrees rather than left to think the data is wrong.
    if undated > 0 {
        let prefix = if placed.is_empty() { "" } else { "  and " };
        println!(
            "  {}",
            ui::dim(&format!(
                "{prefix}{} MusicBrainz does not date closely enough to place",
                ui::plural(undated, "musician")
            ))
        );
    }
}

/// Default number of album pages printed: an album page is long, and a prefix
/// that matches a whole discography should not scroll for a minute.
const DEFAULT_LIMIT: usize = 5;

fn print_album(
    args: &Args,
    catalog: &Catalog,
    release: &Release,
    listening_completed: bool,
    sourced_credits: &[sources::SourcedCreditLink],
    edition_credits: &[sources::SourcedEditionCreditLink],
    parent_works: &[sources::SourcedWorkParentLink],
) -> super::navigation::Navigation {
    let mut navigation = super::navigation::Navigation::default();
    let artist = release
        .album_artist_id
        .and_then(|id| catalog.artist(id))
        .map(|a| a.name.clone())
        .unwrap_or_else(|| "Various Artists".into());
    if let Some(artist_id) = release.album_artist_id {
        navigation.entity(catalog, "Album artist", EntityKind::Artist, artist_id);
    }

    println!(
        "{}",
        ui::section(&super::album_booklet_title(
            catalog,
            release,
            &super::album_listening_title(&release.title, listening_completed)
        ))
    );
    println!("  {}", ui::bold(&artist));
    if let Some(year) = release.year {
        println!("  {year}");
    }
    let labels: Vec<String> = release
        .label_ids
        .iter()
        .filter_map(|&id| catalog.label(id))
        .map(|l| l.name.clone())
        .collect();
    for &label_id in &release.label_ids {
        navigation.entity(catalog, "Label", EntityKind::Label, label_id);
    }
    if !labels.is_empty() {
        let mut line = labels.join(", ");
        if let Some(cat) = &release.catalog_number {
            line.push_str(&format!(" — {cat}"));
        }
        println!("  {}", ui::dim(&line));
    }
    let genres: Vec<String> = catalog
        .genres_of(EntityKind::Release, release.id)
        .into_iter()
        .map(|g| g.name.clone())
        .collect();
    if !genres.is_empty() {
        println!("  {}", ui::dim(&genres.join(", ")));
    }
    println!("  {}", ui::dim(&ui::literal(&release.folder)));
    if let Some(group_id) = release.release_group_id
        && let Some(group) = catalog.release_group(group_id)
    {
        navigation.entity(catalog, "Release group", EntityKind::ReleaseGroup, group.id);
        println!(
            "  {}",
            ui::dim(&format!(
                "release group: {} · {}",
                group.mbid,
                ui::plural(group.release_ids.len(), "local edition")
            ))
        );
        for &edition_id in &group.release_ids {
            if edition_id == release.id {
                continue;
            }
            if let Some(edition) = catalog.release(edition_id) {
                let year = edition
                    .year
                    .map(|year| format!(" ({year})"))
                    .unwrap_or_default();
                println!(
                    "  {}",
                    ui::dim(&ui::literal(&format!(
                        "another edition: {}{year} · {}",
                        edition.title, edition.folder
                    )))
                );
            }
        }
    }
    // Directly under the year, because that is the fact it is derived from and
    // the two are read together. Printed at the foot of the page — where it
    // first went — it read as a note about the track list rather than as an
    // answer about the record.
    say_who_was_in_the_band(args, catalog, release);

    // What is known about these files beyond their tags, in one line.
    //
    // Both answers lived on the track page only, which meant that verifying an
    // album — the unit anybody actually verifies — took one command per track,
    // and that a whole report imported for an artist could look like it had
    // done nothing at all. An album page that says nothing about integrity
    // reads as an album about which nothing is known.
    if let Some(line) = verification(catalog, release) {
        println!("  {}", ui::dim(&line));
    }

    // The same album elsewhere on disk: a copy to remove, or another encoding
    // kept on purpose. Either way the folder is what one needs.
    for (kind, wording) in [
        (DUPLICATE, "also present, same quality:"),
        (OTHER_EDITION, "also present, encoded differently:"),
    ] {
        for other in catalog.related_releases(release.id, kind) {
            if let Some(other) = catalog.release(other) {
                navigation.entity(catalog, "Related edition", EntityKind::Release, other.id);
                let line = ui::literal(&format!("  {wording} {}", other.folder));
                println!(
                    "{}",
                    if kind == DUPLICATE {
                        ui::yellow(&line)
                    } else {
                        ui::dim(&line)
                    }
                );
            }
        }
    }

    println!("{}", ui::section("Tracks"));
    // A box set numbered 1, 2, 3, 1, 2, 3 with nothing saying which disc is a
    // page that cannot be read against the object on the shelf. The model has
    // carried `disc_no` since the first scan; only the page threw it away.
    //
    // The **column set stays the same** — a table that grows a column on some
    // albums and not others is a table nobody can learn, the same rule that
    // keeps `check` reporting in one shape. So the number itself carries the
    // disc, and only where there is more than one to carry.
    let discs = discs_spanned(catalog, release);
    let mut t = Table::new(&["#", "Title", "Duration", "Size", "Format", "Artists"])
        .align(0, Align::Right)
        .align(2, Align::Right)
        .align(3, Align::Right)
        .limit(1, 45)
        .limit(5, 35);
    for &track_id in &release.track_ids {
        let Some(track) = catalog.track(track_id) else {
            continue;
        };
        let file_view = catalog.file_of_track(track);
        let file = file_view.as_deref();
        let performers: Vec<String> = catalog
            .credits_on(EntityKind::Track, track_id)
            .into_iter()
            .filter(|(_, role)| *role == "main")
            .map(|(a, _)| a.name.clone())
            .collect();
        t.push(vec![
            track_number(track, discs),
            track.title.clone(),
            track
                .duration_ms
                .map(text::format_duration)
                .unwrap_or_else(|| "—".into()),
            file.map(|f| text::format_size(catalog.image_entry(track).map_or(f.size, |e| e.size)))
                .unwrap_or_default(),
            file.map(|f| f.properties.quality_label())
                .unwrap_or_default(),
            performers.join(", "),
        ]);
    }
    print!("{}", t.render());

    let mut movements = Table::new(&[
        "#",
        "Work/grouping in tags",
        "Movement in tags",
        "Source parent",
    ])
    .limit(1, 36)
    .limit(2, 36)
    .limit(3, 36);
    let mut movement_count = 0;
    let mut navigated_parents = std::collections::BTreeSet::new();
    for &track_id in &release.track_ids {
        let Some(track) = catalog.track(track_id) else {
            continue;
        };
        let tagged_work = catalog
            .file(track.file_id)
            .and_then(|file| file.first_tag("grouping"))
            .unwrap_or("");
        let tagged_movement = catalog
            .file(track.file_id)
            .map(|file| {
                let title = file.first_tag("movement").unwrap_or("");
                let number = file.first_tag("movementnumber").unwrap_or("");
                let total = file.first_tag("movementtotal").unwrap_or("");
                let position = if !number.is_empty() && !total.is_empty() {
                    format!("{number}/{total}")
                } else {
                    number.to_string()
                };
                match (position.is_empty(), title.is_empty()) {
                    (true, _) => title.to_string(),
                    (false, true) => position,
                    (false, false) => format!("{position} · {title}"),
                }
            })
            .unwrap_or_default();
        let mut parents: Vec<_> = parent_works
            .iter()
            .filter(|link| {
                link.trusted && link.applicable_recording_ids.contains(&track.recording_id)
            })
            .collect();
        parents.sort_by(|left, right| left.parent.mbid.cmp(&right.parent.mbid));
        parents.dedup_by(|left, right| left.parent.mbid == right.parent.mbid);
        if tagged_movement.is_empty() && parents.is_empty() {
            continue;
        }
        let parent_names: Vec<_> = parents
            .iter()
            .map(|link| {
                if navigated_parents.insert(link.parent.mbid.clone()) {
                    navigation.add(
                        "Parent work",
                        format!(
                            "aede work {}",
                            super::navigation::shell_arg(&link.parent.mbid)
                        ),
                    );
                }
                let title = if link.parent.title.is_empty() {
                    link.parent.mbid.clone()
                } else {
                    link.parent.title.clone()
                };
                format!("{title} ({})", link.source)
            })
            .collect();
        movements.push(vec![
            track_number(track, discs),
            tagged_work.into(),
            tagged_movement,
            parent_names.join(" / "),
        ]);
        movement_count += 1;
    }
    if movement_count > 0 {
        println!("{}", ui::section("Works and movements"));
        print!("{}", movements.render());
    }

    let edition_personnel: Vec<_> = catalog
        .credits
        .iter()
        .filter(|credit| {
            credit.entity_kind == EntityKind::Release
                && credit.entity_id == release.id
                && credit.role != "album"
        })
        .collect();
    if !edition_personnel.is_empty() {
        println!("{}", ui::section("Edition credits in tags"));
        let mut people = Table::new(&["Artist", "Role", "Source"]);
        for credit in edition_personnel {
            if let Some(artist) = catalog.artist(credit.artist_id) {
                people.push(vec![
                    artist.name.clone(),
                    role_label(&credit.role),
                    credit.source.clone(),
                ]);
                navigation.entity(catalog, "Credited artist", EntityKind::Artist, artist.id);
            }
        }
        print!("{}", people.render());
    }

    let duration = release
        .track_ids
        .iter()
        .filter_map(|&id| catalog.track(id))
        .filter_map(|t| t.duration_ms)
        .fold(0, u64::saturating_add);
    let size = release
        .track_ids
        .iter()
        .filter_map(|&id| catalog.track(id))
        .filter_map(|t| catalog.file(t.file_id))
        .map(|f| f.size)
        .fold(0, u64::saturating_add);
    println!(
        "  {}",
        ui::dim(&summary(discs, release.track_ids.len(), duration, size))
    );

    // Credits other than the main performance.
    let mut others: std::collections::BTreeMap<String, std::collections::BTreeSet<String>> =
        Default::default();
    for &track_id in &release.track_ids {
        for credit in catalog.credits.iter().filter(|credit| {
            credit.entity_kind == EntityKind::Track && credit.entity_id == track_id
        }) {
            if credit.role != "main"
                && let Some(artist) = catalog.artist(credit.artist_id)
            {
                navigation.entity(catalog, "Credited artist", EntityKind::Artist, artist.id);
                let attributes = credit
                    .attributes
                    .iter()
                    .map(|attribute| attribute.name.clone())
                    .collect::<Vec<_>>();
                let name = match attributes.is_empty() {
                    true => artist.name.clone(),
                    false => format!("{} ({})", artist.name, attributes.join(", ")),
                };
                others.entry(credit.role.clone()).or_default().insert(name);
            }
        }
    }
    if !others.is_empty() {
        println!("{}", ui::section("Credits"));
        let mut t = Table::new(&["Role", "Artists"]).limit(1, 60);
        for (role, names) in others {
            t.push(vec![
                role_label(&role),
                names.into_iter().collect::<Vec<_>>().join(", "),
            ]);
        }
        print!("{}", t.render());
    }
    let recording_ids: std::collections::BTreeSet<Id> = release
        .track_ids
        .iter()
        .filter_map(|&track_id| catalog.track(track_id))
        .map(|track| track.recording_id)
        .collect();
    for &recording_id in &recording_ids {
        navigation.entity(catalog, "Recording", EntityKind::Recording, recording_id);
    }
    super::print_sourced_credits(
        catalog,
        sourced_credits
            .iter()
            .filter(|link| {
                link.applicable_recording_ids
                    .iter()
                    .any(|id| recording_ids.contains(id))
            })
            .cloned()
            .collect(),
    );
    for link in sourced_credits.iter().filter(|link| {
        link.trusted
            && link
                .applicable_recording_ids
                .iter()
                .any(|id| recording_ids.contains(id))
    }) {
        navigation.source_artist(&link.credit.artist_mbid);
    }
    super::print_sourced_edition_credits(
        catalog,
        edition_credits
            .iter()
            .filter(|link| link.release_id == release.id)
            .cloned()
            .collect(),
    );
    for link in edition_credits
        .iter()
        .filter(|link| link.trusted && link.release_id == release.id)
    {
        navigation.source_artist(&link.credit.artist_mbid);
    }
    navigation
}

/// How many discs the release actually spans.
///
/// A missing `disc_no` counts as the first, which is what the model does when
/// it orders tracks: a single-disc album whose tags omit the field must not
/// read as a two-disc set.
fn discs_spanned(catalog: &Catalog, release: &aede_core::model::Release) -> usize {
    release
        .track_ids
        .iter()
        .filter_map(|&id| catalog.track(id))
        .map(|t| t.disc_no.unwrap_or(1))
        .collect::<std::collections::BTreeSet<u32>>()
        .len()
}

/// The number as it should be read: `7` on one disc, `2-07` across several.
fn track_number(track: &aede_core::model::Track, discs: usize) -> String {
    let Some(number) = track.track_no else {
        return "—".to_string();
    };
    match discs > 1 {
        // Zero-padded on a multi-disc set so the column lines up: `2-7` beside
        // `2-11` reads as two different widths of the same thing.
        true => format!("{}-{number:02}", track.disc_no.unwrap_or(1)),
        false => number.to_string(),
    }
}

/// How many of an album's tracks were read by a method, and what came of it.
#[derive(Default, PartialEq, Debug)]
struct Reading {
    /// Files the method has an answer about.
    seen: usize,
    /// Files it found in order.
    good: usize,
    /// Files it found damaged, or whose checksum disagreed.
    bad: usize,
    /// Files whose answer no longer describes the bytes on disk.
    stale: usize,
}

/// One line saying what has been verified about this album, or nothing.
///
/// Two independent methods can speak here and both are named, because they do
/// not prove the same thing: Aède's own `check` reads the container checksums,
/// an imported report decoded the audio. When they disagree that is the most
/// interesting fact on the page, and it cannot show up at all if only one of
/// them is displayed.
fn verification(catalog: &Catalog, release: &Release) -> Option<String> {
    let files: Vec<&aede_core::model::AudioFile> = release
        .track_ids
        .iter()
        .filter_map(|&id| catalog.track(id))
        .filter_map(|t| catalog.file(t.file_id))
        .collect();
    let total = files.len();

    let mut checked = Reading::default();
    for record in files.iter().filter_map(|f| f.integrity.as_ref()) {
        use aede_core::audit::integrity::Verdict;
        match &record.verdict {
            // "Nothing to check" is not a reading: a WAV carries no checksum,
            // and counting it as verified would promise something the format
            // cannot give.
            Verdict::NothingToCheck => continue,
            Verdict::Intact => checked.good += 1,
            Verdict::Damaged { .. } => checked.bad += 1,
        }
        checked.seen += 1;
    }

    let mut by_source: std::collections::BTreeMap<&str, Reading> = Default::default();
    for file in &files {
        for record in catalog.analyses_of(file) {
            let reading = by_source.entry(record.source.as_str()).or_default();
            reading.seen += 1;
            if !record.still_applies(file.size, file.mtime) {
                reading.stale += 1;
            } else if record.md5_failed() {
                reading.bad += 1;
            } else if record.md5_state.is_some() {
                reading.good += 1;
            }
        }
    }

    let mut parts = Vec::new();
    if checked.seen > 0 {
        parts.push(format!(
            "checked: {}",
            wording(&checked, total, "intact", "damaged")
        ));
    }
    for (source, reading) in &by_source {
        parts.push(format!(
            "{source}: {}",
            wording(reading, total, "MD5 matches", "MD5 failed")
        ));
    }
    match parts.is_empty() {
        true => None,
        false => Some(parts.join(" · ")),
    }
}

/// `12 intact`, `9 of 12 intact`, `11 intact, 1 damaged`, `2 stale`.
///
/// The denominator appears only when the method did not cover the whole album,
/// because "12 of 12" on every page is a fraction nobody reads twice — and its
/// absence is what makes the one page saying "9 of 12" visible. A count of zero
/// is never printed either: "0 MD5 matches, 1 failed" says the same thing twice
/// and buries the half that matters.
fn wording(reading: &Reading, total: usize, good: &str, bad: &str) -> String {
    // A report that measured the spectrum but never opened the checksum has
    // said nothing about matching, and "0 of 12 MD5 matches" would read as
    // twelve failures.
    if reading.good == 0 && reading.bad == 0 && reading.stale == 0 {
        return format!("{} analysed", reading.seen);
    }
    let mut parts = Vec::new();
    if reading.good > 0 {
        parts.push(match reading.seen == total {
            true => format!("{} {good}", reading.good),
            false => format!("{} of {total} {good}", reading.good),
        });
    }
    if reading.bad > 0 {
        parts.push(format!("{} {bad}", reading.bad));
    }
    if reading.stale > 0 {
        parts.push(format!("{} stale", reading.stale));
    }
    parts.join(", ")
}

/// The line under the tracks: what the object is, in one breath.
///
/// The disc count leads it, and only when there is more than one — the same
/// rule the `#` column follows, for the same reason: "1 disc" under every
/// album in the library is a word that never carries information, and the eye
/// stops reading a line that is always the same. On a box set it is the first
/// thing asked ("is my rip complete?"), and counting the `2-xx` rows by hand to
/// find out is exactly the work the page exists to save.
///
/// It says how many discs are **here**, not how many the tags claim: a set
/// missing its fourth disc must read as three, or the page reassures the user
/// about a hole it is looking straight at.
fn summary(discs: usize, tracks: usize, duration_ms: u64, size: u64) -> String {
    let mut parts = Vec::new();
    if discs > 1 {
        parts.push(ui::plural(discs, "disc"));
    }
    parts.push(ui::plural(tracks, "track"));
    parts.push(text::format_duration(duration_ms));
    parts.push(text::format_size(size));
    parts.join(" · ")
}

#[cfg(test)]
#[path = "album_tests.rs"]
mod tests;
