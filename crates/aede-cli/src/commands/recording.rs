//! The `recording` command: one recorded performance and its local placements.

use aede_core::model::EntityKind;
use aede_core::sources;

use super::{
    Res, data_dir, load,
    navigation::{Navigation, open_command},
};
use crate::args::Args;
use crate::ui::{self, Table};

pub fn show_recording(args: &Args) -> Res {
    let catalog = load(args)?;
    let query = args.positionals.join(" ");
    if query.trim().is_empty() {
        return Err("give a recording title or MusicBrainz ID".into());
    }
    let found = catalog.find_recordings(&query);
    if found.is_empty() {
        return Err(format!("no recording matches \"{query}\"").into());
    }
    if found.len() > 1 {
        let mut message = format!(
            "{} recordings match \"{query}\"; use an exact recording reference",
            found.len()
        );
        let mut commands = found
            .iter()
            .filter_map(|recording| open_command(&catalog, EntityKind::Recording, recording.id));
        for command in commands.by_ref().take(30) {
            message.push_str("\n  ");
            message.push_str(&command);
        }
        if commands.next().is_some() {
            message.push_str("\n  More matches are available in aede search.");
        }
        return Err(message.into());
    }
    let recording = found[0];
    println!("{}", ui::section(&ui::literal(&recording.title)));
    if let Some(mbid) = &recording.mbid {
        println!(
            "  {}",
            ui::dim(&ui::literal(&format!("MusicBrainz recording: {mbid}")))
        );
    }
    let mut navigation = Navigation::default();
    let mut placements = Table::new(&["Album", "Track", "File"]);
    for &track_id in &recording.track_ids {
        let Some(track) = catalog.track(track_id) else {
            continue;
        };
        let album = track
            .release_id
            .and_then(|id| catalog.release(id))
            .map(|r| r.title.as_str())
            .unwrap_or("—");
        if let Some(release_id) = track.release_id {
            navigation.entity(&catalog, "Album placement", EntityKind::Release, release_id);
        }
        navigation.entity(&catalog, "Track placement", EntityKind::Track, track.id);
        let file = catalog
            .file(track.file_id)
            .map(|f| f.path.as_str())
            .unwrap_or("—");
        placements.push(vec![
            ui::literal(album),
            ui::literal(&track.title),
            ui::literal(file),
        ]);
    }
    println!("{}", placements.render());
    for &work_id in &recording.work_ids {
        if let Some(work) = catalog.work(work_id) {
            println!(
                "  work: {} ({})",
                ui::literal(&work.title),
                ui::literal(&work.mbid)
            );
            navigation.entity(&catalog, "Work", EntityKind::Work, work.id);
        }
    }
    let held = sources::load(&sources::sources_path(&data_dir(args)))?.unwrap_or_default();
    let artists = aede_core::credit_artists::CreditArtists::new(&catalog, &held);
    for link in held
        .work_links(&catalog)
        .into_iter()
        .filter(|link| link.recording_id == recording.id)
    {
        let attributes = link
            .work
            .attributes
            .iter()
            .map(|attribute| attribute.name.as_str())
            .collect::<Vec<_>>();
        let qualified = match attributes.is_empty() {
            true => String::new(),
            false => format!(" · {}", ui::literal(&attributes.join(", "))),
        };
        println!(
            "  source work: {} ({}){qualified} — {} · {} · {}",
            ui::literal(&link.work.title),
            ui::literal(&link.work.mbid),
            ui::literal(&link.source),
            super::source_status(link.confidence, link.review, link.trusted),
            ui::since(link.fetched_at)
        );
        if link.trusted {
            navigation.source_work("Source work", &link.work.mbid);
        }
    }
    let source_credits: Vec<_> = held
        .credit_links(&catalog)
        .into_iter()
        .filter(|link| link.applicable_recording_ids.contains(&recording.id))
        .collect();
    for link in &source_credits {
        if !link.trusted || link.excluded {
            continue;
        }
        navigation.credit_artist(&catalog, &artists, &link.credit);
    }
    super::print_sourced_credits(&catalog, source_credits);
    super::panel_for(args, &catalog, EntityKind::Recording, recording.id);
    navigation.print();
    Ok(())
}
