//! The `work` command: a composition and the recordings that realize it.

use std::collections::{BTreeMap, BTreeSet};

use aede_core::musicbrainz::{id_key, same_id};
use aede_core::{model::EntityKind, sources, text};

use super::{Res, data_dir, load, navigation::Navigation};
use crate::args::Args;
use crate::ui::{self, Table};

pub fn show_work(args: &Args) -> Res {
    let catalog = load(args)?;
    let query = args.positionals.join(" ");
    if query.trim().is_empty() {
        return Err("give a work title or MusicBrainz ID".into());
    }
    let held = sources::load(&sources::sources_path(&data_dir(args)))?.unwrap_or_default();
    let artists = aede_core::credit_artists::CreditArtists::new(&catalog, &held);
    let family = held.work_parent_links(&catalog);
    let mut found = catalog.find_works(&query);
    let mut sourced = held.find_sourced_works(&catalog, &query);
    sourced.retain(|work| !found.iter().any(|local| same_id(&local.mbid, &work.mbid)));
    let wanted = text::normalize(&query);
    let mut parent_only: BTreeMap<String, (String, String)> = BTreeMap::new();
    for link in family.iter().filter(|link| link.trusted) {
        let title_matches = if wanted.is_empty() {
            link.parent.title.trim() == query.trim()
        } else {
            text::normalize(&link.parent.title).contains(&wanted)
        };
        if same_id(&link.parent.mbid, &query) || title_matches {
            let (mbid, title) = parent_only
                .entry(id_key(&link.parent.mbid).into_owned())
                .or_insert_with(|| (link.parent.mbid.clone(), String::new()));
            if link.parent.mbid < *mbid {
                mbid.clone_from(&link.parent.mbid);
            }
            if title.is_empty() && !link.parent.title.is_empty() {
                *title = link.parent.title.clone();
            }
        }
    }
    parent_only.retain(|_, (mbid, _)| {
        !found.iter().any(|work| same_id(&work.mbid, mbid))
            && !sourced.iter().any(|work| same_id(&work.mbid, mbid))
    });
    let exact = |id: &str| same_id(id, &query);
    if found.iter().any(|work| exact(&work.mbid))
        || sourced.iter().any(|work| exact(&work.mbid))
        || parent_only.values().any(|(mbid, _)| exact(mbid))
    {
        found.retain(|work| exact(&work.mbid));
        sourced.retain(|work| exact(&work.mbid));
        parent_only.retain(|_, (mbid, _)| exact(mbid));
    }
    let local_count = found
        .iter()
        .map(|work| id_key(&work.mbid))
        .collect::<BTreeSet<_>>()
        .len();
    let count = local_count + sourced.len() + parent_only.len();
    if count == 0 {
        return Err(format!("no work matches \"{query}\"").into());
    }
    if count > 1 {
        return Err(format!("{count} works match \"{query}\"; use its MusicBrainz ID").into());
    }

    let parent = parent_only.into_values().next();
    let selected_id = found
        .first()
        .map(|work| work.mbid.clone())
        .or_else(|| sourced.first().map(|work| work.mbid.clone()))
        .or_else(|| parent.as_ref().map(|(mbid, _)| mbid.clone()))
        .ok_or("work identity could not be resolved")?;
    if found.is_empty() || !same_id(&selected_id, &query) {
        // A provider spelling (including a parent title) selects an identity.
        // Open its complete page even when the local title is different.
        found = catalog.find_works(&selected_id);
        found.retain(|work| same_id(&work.mbid, &selected_id));
    }
    if found.len() > 1 || (found.is_empty() && parent.is_some()) {
        sourced = held.find_sourced_works(&catalog, &selected_id);
        sourced.retain(|work| same_id(&work.mbid, &selected_id));
    }
    if found.len() > 1 {
        let confirmed: BTreeSet<_> = sourced
            .iter()
            .flat_map(|work| &work.links)
            .map(|link| link.recording_id)
            .collect();
        if confirmed.is_empty()
            || found
                .iter()
                .flat_map(|work| &work.recording_ids)
                .any(|id| !confirmed.contains(id))
        {
            return Err(
                "this work ID matches several local catalogue rows; run aede scan to rebuild the catalogue"
                    .into(),
            );
        }
        // As on the HTTP card, an independently complete source view need not
        // choose a title or a local relation panel from the duplicated rows.
        found.clear();
    }

    if let Some(work) = found.first() {
        println!("{}", ui::section(&ui::literal(&work.title)));
        println!(
            "  {}",
            ui::dim(&ui::literal(&format!("MusicBrainz work: {}", work.mbid)))
        );
        let work_links = held.observed_work_links(&catalog);
        let recording_ids = recordings_of_work(work, &work_links);
        print_recordings(&catalog, &recording_ids);
        let mut navigation = Navigation::default();
        for &recording_id in &recording_ids {
            navigation.entity(&catalog, "Recording", EntityKind::Recording, recording_id);
        }
        print_family(&family, &work.mbid, &mut navigation);
        for link in work_links
            .into_iter()
            .filter(|link| same_id(&link.work.mbid, &work.mbid))
        {
            let confidence = super::source_status(link.confidence, link.review, link.trusted);
            println!(
                "  {}",
                ui::dim(&ui::literal(&format!(
                    "source evidence: {} · {} · {}",
                    link.source,
                    confidence,
                    ui::since(link.fetched_at)
                )))
            );
        }
        let credits: Vec<_> = held
            .credit_links(&catalog)
            .into_iter()
            .filter(|link| {
                link.work
                    .as_ref()
                    .is_some_and(|linked| same_id(&linked.mbid, &work.mbid))
            })
            .collect();
        for link in &credits {
            if !link.trusted || link.excluded {
                continue;
            }
            navigation.credit_artist(&catalog, &artists, &link.credit);
        }
        super::print_sourced_credits(&catalog, credits);
        super::panel_for(args, &catalog, EntityKind::Work, work.id);
        navigation.print();
        return Ok(());
    }

    if let Some((mbid, title)) = parent.filter(|_| sourced.is_empty()) {
        println!(
            "{}",
            ui::section(&ui::literal(if title.is_empty() { &mbid } else { &title }))
        );
        println!(
            "  {}",
            ui::dim(&ui::literal(&format!("MusicBrainz work: {mbid}")))
        );
        println!(
            "  {}",
            ui::dim("external part-of-work evidence; local tags are unchanged")
        );
        let mut navigation = Navigation::default();
        print_family(&family, &mbid, &mut navigation);
        navigation.print();
        return Ok(());
    }

    let work = &sourced[0];
    let title = if work.title.is_empty() {
        "Untitled work"
    } else {
        &work.title
    };
    println!("{}", ui::section(&ui::literal(title)));
    println!(
        "  {}",
        ui::dim(&ui::literal(&format!("MusicBrainz work: {}", work.mbid)))
    );
    println!(
        "  {}",
        ui::dim("external evidence; local tags are unchanged")
    );
    let recording_ids = work.links.iter().map(|link| link.recording_id).collect();
    print_recordings(&catalog, &recording_ids);
    let mut navigation = Navigation::default();
    for &recording_id in &recording_ids {
        navigation.entity(&catalog, "Recording", EntityKind::Recording, recording_id);
    }
    print_family(&family, &work.mbid, &mut navigation);
    for link in held
        .observed_work_links(&catalog)
        .into_iter()
        .filter(|link| same_id(&link.work.mbid, &work.mbid))
    {
        let attributes = link
            .work
            .attributes
            .iter()
            .map(|attribute| attribute.name.as_str())
            .collect::<Vec<_>>();
        let qualified = match attributes.is_empty() {
            true => String::new(),
            false => format!(" · {}", attributes.join(", ")),
        };
        println!(
            "  {}",
            ui::dim(&ui::literal(&format!(
                "{} · {} · {}{qualified}",
                link.source,
                super::source_status(link.confidence, link.review, link.trusted),
                ui::since(link.fetched_at)
            )))
        );
    }
    let credits: Vec<_> = held
        .credit_links(&catalog)
        .into_iter()
        .filter(|link| {
            link.work
                .as_ref()
                .is_some_and(|linked| same_id(&linked.mbid, &work.mbid))
        })
        .collect();
    for link in &credits {
        if link.trusted && !link.excluded {
            navigation.credit_artist(&catalog, &artists, &link.credit);
        }
    }
    super::print_sourced_credits(&catalog, credits);
    navigation.print();
    Ok(())
}

fn recordings_of_work(
    work: &aede_core::model::Work,
    links: &[sources::SourcedWorkLink],
) -> BTreeSet<u32> {
    work.recording_ids
        .iter()
        .copied()
        .chain(
            links
                .iter()
                .filter(|link| {
                    link.trusted
                        && link.asserts_performance()
                        && same_id(&link.work.mbid, &work.mbid)
                })
                .map(|link| link.recording_id),
        )
        .collect()
}

/// Shows only asserted parent/part identities. A matching title never invents
/// a work relationship, and a rejected/uncertain source is evidence but not a
/// navigation target.
fn print_family(
    family: &[sources::SourcedWorkParentLink],
    mbid: &str,
    navigation: &mut Navigation,
) {
    let mut parents: Vec<_> = family
        .iter()
        .filter(|link| same_id(&link.child_mbid, mbid))
        .collect();
    parents.sort_by(|left, right| {
        id_key(&left.parent.mbid)
            .cmp(&id_key(&right.parent.mbid))
            .then_with(|| left.source.cmp(&right.source))
            .then_with(|| right.trusted.cmp(&left.trusted))
            .then_with(|| right.fetched_at.cmp(&left.fetched_at))
            .then_with(|| left.parent.mbid.cmp(&right.parent.mbid))
    });
    parents.dedup_by(|left, right| {
        same_id(&left.parent.mbid, &right.parent.mbid) && left.source == right.source
    });
    if !parents.is_empty() {
        println!("{}", ui::section("Part of"));
        let mut rows = Table::new(&["Work", "Position", "Evidence"]);
        for link in parents {
            let title = if link.parent.title.is_empty() {
                &link.parent.mbid
            } else {
                &link.parent.title
            };
            rows.push(vec![
                ui::literal(title),
                ui::literal(&part_position(&link.parent)),
                ui::literal(&format!(
                    "{} · {}",
                    link.source,
                    super::source_status(link.confidence, link.review, link.trusted)
                )),
            ]);
            if link.trusted {
                navigation.source_work("Parent work", &link.parent.mbid);
            }
        }
        print!("{}", rows.render());
    }

    let mut children: Vec<_> = family
        .iter()
        .filter(|link| same_id(&link.parent.mbid, mbid))
        .collect();
    children.sort_by(|left, right| {
        id_key(&left.child_mbid)
            .cmp(&id_key(&right.child_mbid))
            .then_with(|| left.source.cmp(&right.source))
            .then_with(|| right.trusted.cmp(&left.trusted))
            .then_with(|| right.fetched_at.cmp(&left.fetched_at))
            .then_with(|| left.child_mbid.cmp(&right.child_mbid))
    });
    children.dedup_by(|left, right| {
        same_id(&left.child_mbid, &right.child_mbid) && left.source == right.source
    });
    children.sort_by(|left, right| {
        left.parent
            .order
            .unwrap_or(u32::MAX)
            .cmp(&right.parent.order.unwrap_or(u32::MAX))
            .then_with(|| left.child_title.cmp(&right.child_title))
            .then_with(|| id_key(&left.child_mbid).cmp(&id_key(&right.child_mbid)))
    });
    if !children.is_empty() {
        println!("{}", ui::section("Parts in the library"));
        let mut rows = Table::new(&["Part", "Position", "Evidence"]);
        for link in children {
            rows.push(vec![
                ui::literal(&if link.child_title.is_empty() {
                    link.child_mbid.clone()
                } else {
                    link.child_title.clone()
                }),
                ui::literal(&part_position(&link.parent)),
                ui::literal(&format!(
                    "{} · {}",
                    link.source,
                    super::source_status(link.confidence, link.review, link.trusted)
                )),
            ]);
            if link.trusted {
                navigation.source_work("Part", &link.child_mbid);
            }
        }
        print!("{}", rows.render());
    }
}

fn part_position(parent: &sources::WorkParentLink) -> String {
    let mut parts: Vec<String> = parent
        .attributes
        .iter()
        .map(|attribute| attribute.name.clone())
        .collect();
    if let Some(order) = parent.order {
        parts.push(format!("#{order}"));
    }
    if parts.is_empty() {
        "—".into()
    } else {
        parts.join(" · ")
    }
}

fn print_recordings(catalog: &aede_core::model::Catalog, recording_ids: &BTreeSet<u32>) {
    let mut rows = Table::new(&["Recording", "MusicBrainz ID", "Placements"]);
    for &recording_id in recording_ids {
        if let Some(recording) = catalog.recording(recording_id) {
            rows.push(vec![
                ui::literal(&recording.title),
                ui::literal(&recording.mbid.clone().unwrap_or_else(|| "—".into())),
                recording.track_ids.len().to_string(),
            ]);
        }
    }
    println!("{}", rows.render());
}

#[cfg(test)]
#[path = "work_tests.rs"]
mod tests;
