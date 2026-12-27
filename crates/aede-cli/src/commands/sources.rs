//! The `sources` command: what somebody else said about this library.
//!
//! The catalog holds what the files say, the annotation file holds what you
//! say, and `sources.json` holds what a source says — MusicBrainz first, a
//! plugin later. This is the command that shows it, takes it in, and drops it.
//!
//! It exists before anything fetches, on purpose. A store that can only be
//! filled over the network can only be tested over the network, and the layer
//! is worth more than that: `--import` reads a document in exactly the shape
//! the file has, so the whole of it — attachment, agreement, removal — can be
//! exercised offline, and so can a bug report.
//!
//! The shape follows `aede import`, which does the same job for another tool's
//! analyses: `--list` says what is held, `--forget` removes it, `--source`
//! narrows to one. Two stores of what somebody else said should not be learned
//! twice.

use aede_core::model::{Catalog, EntityKind, Id};
#[cfg(test)]
use aede_core::sources::Confidence;
use aede_core::sources::{self, Facts, LabelFacts, SourceRecord, Sources, Verdict};
use aede_core::user::EntityRef;
use std::collections::BTreeMap;

use super::{Res, data_dir, load_catalog};
use crate::args::Args;
use crate::ui::{self, Align, Table};

pub fn sources(args: &Args) -> Res {
    if args.has("yes") && !args.has("forget") {
        return Err("--yes requires --forget for sources".into());
    }
    let operations: Vec<&str> = ["import", "template", "export", "forget", "list"]
        .into_iter()
        .filter(|option| args.has(option))
        .collect();
    if operations.len() > 1 {
        return Err(
            "choose one sources operation: --import, --template, --export, --forget, or --list"
                .into(),
        );
    }
    if args.has("source") {
        if !args.has("list") && !args.has("forget") && !args.has("template") {
            return Err("--source is used with --list, --forget, or --template".into());
        }
        if args
            .value("source")
            .is_none_or(|value| value.trim().is_empty())
        {
            return Err("--source expects a non-empty source name".into());
        }
    }
    if args.has("output") && !args.has("export") && !args.has("template") {
        return Err("--output is used with --export or --template".into());
    }
    if !args.positionals.is_empty() && !args.has("template") {
        return Err("names select entities only with --template on sources".into());
    }
    let dir = data_dir(args);
    let path = sources::sources_path(&dir);

    if args.has("import") {
        return import(args, &path);
    }
    if args.has("template") {
        return template(args);
    }
    if args.has("export") {
        return export(args, &path);
    }
    if args.has("forget") {
        return forget(args, &path);
    }

    let held = sources::load_all(&path)?.unwrap_or_default();
    let only = args.value("source");
    if only.is_none()
        && held.records.is_empty()
        && held.reviews.is_empty()
        && held.credit_exclusions.is_empty()
    {
        println!("{}", ui::section("Sources"));
        println!("  {}", ui::dim("nothing has been fetched yet"));
        // The store being empty is not the same as the feature being absent,
        // and a reader who cannot tell which will conclude the wrong one.
        println!(
            "  {}",
            ui::dim("aede sources --import <file> takes in a document by hand")
        );
        return Ok(());
    }

    // Independent decisions do not need a catalogue. Source attachments can
    // wait for a scan and never depend on the separate analysis store.
    let catalog = if held
        .records
        .iter()
        .any(|r| only.is_none_or(|s| r.source == s))
    {
        let catalogue_path = aede_core::store::catalog_path(&dir);
        aede_core::store::load_catalog_only(&catalogue_path)?.unwrap_or_default()
    } else {
        Catalog::default()
    };
    match args.has("list") {
        true => list(&held, &catalog, only),
        false => summary(&held, &catalog),
    }
}

#[derive(Default)]
struct SourceSummary {
    records: usize,
    attached: usize,
    reviews: usize,
    exclusions: usize,
    last_fetch: Option<u64>,
}

/// One line per source: how much it said, and how much of it lands.
fn summary(held: &Sources, catalog: &Catalog) -> Res {
    println!("{}", ui::section("Sources"));

    let mut counts = BTreeMap::<&str, SourceSummary>::new();
    for record in &held.records {
        let source = counts.entry(&record.source).or_default();
        source.records += 1;
        source.attached += usize::from(record.entity().resolve(catalog).is_some());
        source.last_fetch = source.last_fetch.max(Some(record.fetched_at));
    }
    for review in &held.reviews {
        counts.entry(&review.source).or_default().reviews += 1;
    }
    for exclusion in &held.credit_exclusions {
        counts
            .entry(&exclusion.relation.provenance)
            .or_default()
            .exclusions += 1;
    }

    let mut table = Table::new(&[
        "Source",
        "Records",
        "Attached",
        "Waiting",
        "Reviews",
        "Credit exclusions",
        "Last fetch",
    ])
    .align(1, Align::Right)
    .align(2, Align::Right)
    .align(3, Align::Right)
    .align(4, Align::Right)
    .align(5, Align::Right);

    let mut waiting = 0;
    for (name, source) in counts {
        let waiting_here = source.records - source.attached;
        waiting += waiting_here;
        table.push(vec![
            ui::literal(name),
            source.records.to_string(),
            source.attached.to_string(),
            waiting_here.to_string(),
            source.reviews.to_string(),
            source.exclusions.to_string(),
            source.last_fetch.map_or_else(|| "—".to_owned(), ui::since),
        ]);
    }
    println!("{}", table.render());

    // A count of what is waiting means nothing without the reason, and the
    // reason is always the same one: the catalog does not hold that entity
    // yet. Saying so here is what stops it reading as a failure.
    if waiting > 0 {
        // Both verbs agree with the count, because `ui::plural` puts the count
        // in the sentence and the rest of the sentence has to follow it.
        let (name, kept) = match waiting {
            1 => ("names", "is"),
            _ => ("name", "are"),
        };
        println!(
            "  {}",
            ui::dim(&format!(
                "{} {name} nothing this catalog holds yet, and {kept} kept until it does",
                ui::plural(waiting, "record")
            ))
        );
    }
    Ok(())
}

/// Saved evidence and decisions, including decisions for a currently absent claim.
fn list(held: &Sources, catalog: &Catalog, only: Option<&str>) -> Res {
    let selected = |source: &str| only.is_none_or(|wanted| wanted == source);
    let rows: Vec<&SourceRecord> = held
        .records
        .iter()
        .filter(|r| selected(&r.source))
        .collect();
    let reviews: Vec<_> = held
        .reviews
        .iter()
        .filter(|r| selected(&r.source))
        .collect();
    let exclusions: Vec<_> = held
        .credit_exclusions
        .iter()
        .filter(|r| selected(&r.relation.provenance))
        .collect();
    if rows.is_empty() && reviews.is_empty() && exclusions.is_empty() {
        println!("{}", ui::section("Sources"));
        println!(
            "  {}",
            ui::dim(&ui::literal(&match only {
                Some(name) => format!("nothing is stored from \"{name}\""),
                None => "no source records or decisions are stored".to_string(),
            }))
        );
        return Ok(());
    }

    if !rows.is_empty() {
        println!("{}", ui::section("What sources say"));
        let mut table = Table::new(&["Entity", "Source", "Confidence", "Says", "Where"])
            .limit(0, 42)
            .limit(3, 46);
        let now = aede_core::clock::now_seconds();
        for record in &rows {
            let entity = record.entity();
            let description = if record.discogs_profile_needs_refresh(now) {
                ui::dim("profile awaiting refresh")
            } else {
                ui::literal(&says(&record.facts))
            };
            table.push(vec![
                ui::literal(&format!("{} {}", entity.kind.as_str(), entity.key)),
                ui::literal(&record.source),
                super::source_status(
                    record.confidence,
                    held.review_for(record).map(|review| review.decision),
                    held.is_trusted(catalog, record),
                ),
                description,
                if entity.resolve(catalog).is_some() {
                    "in the catalog"
                } else {
                    "waiting"
                }
                .into(),
            ]);
        }
        println!("{}", table.render());
        println!("  {}", ui::dim(&ui::plural(rows.len(), "record")));
    }
    if !reviews.is_empty() {
        println!("{}", ui::section("Source reviews"));
        let mut table = Table::new(&["Entity", "Source", "Source ID", "Decision"]).limit(0, 42);
        for review in reviews {
            table.push(vec![
                ui::literal(&review.entity.to_token()),
                ui::literal(&review.source),
                ui::literal(review.source_id.as_deref().unwrap_or("—")),
                match review.decision {
                    sources::ReviewDecision::Accepted => "accepted".into(),
                    sources::ReviewDecision::Rejected => "rejected".into(),
                },
            ]);
        }
        println!("{}", table.render());
    }
    if !exclusions.is_empty() {
        println!("{}", ui::section("Credit exclusions"));
        let mut table = Table::new(&[
            "ID",
            "Artist",
            "Role",
            "Target",
            "Source",
            "Relationship ID",
        ])
        .limit(1, 36)
        .limit(3, 42);
        for exclusion in exclusions {
            let relation = &exclusion.relation;
            table.push(vec![
                relation.id(),
                ui::literal(&relation.source.to_token()),
                ui::literal(&relation.kind),
                ui::literal(&relation.target.to_token()),
                ui::literal(&relation.provenance),
                ui::literal(relation.provider_source_id().unwrap_or("—")),
            ]);
        }
        println!("{}", table.render());
    }
    Ok(())
}

/// What a record says, short enough for a column.
fn says(facts: &Facts) -> String {
    let mut parts: Vec<String> = Vec::new();
    match facts {
        Facts::Track(t) => {
            // What it heard, in the order somebody reads it: who, then what.
            // The score leads nothing — it qualifies the rest, and a line
            // opening with a number reads as a measurement of the file.
            if !t.artists.is_empty() {
                parts.push(t.artists.join(", "));
            }
            if let Some(title) = &t.title {
                parts.push(title.clone());
            }
            if let Some(album) = &t.album {
                parts.push(album.clone());
            }
            if !t.works.is_empty() {
                parts.push(format!("{} work link(s)", t.works.len()));
            }
            if !t.credits.is_empty() {
                parts.push(ui::plural(t.credits.len(), "recording credit"));
            }
            if let Some(recording) = &t.recording {
                parts.push(format!("recording: {recording}"));
            }
            if let Some(score) = t.score {
                parts.push(format!("{score}% sure"));
            }
        }
        Facts::Artist(a) => {
            if let Some(kind) = &a.kind {
                parts.push(kind.clone());
            }
            if let Some(known) = &a.disambiguation {
                parts.push(known.clone());
            }
            if let Some(area) = a.area.as_ref().or(a.country_code.as_ref()) {
                parts.push(area.clone());
            }
            match (&a.began, &a.ended) {
                (Some(from), Some(to)) => parts.push(format!("{from}–{to}")),
                (Some(from), None) => parts.push(format!("{from}–")),
                (None, Some(to)) => parts.push(format!("ended {to}")),
                _ => {}
            }
            if let Some(active) = a.active {
                parts.push(match active {
                    true => "still active".to_string(),
                    false => "ended".to_string(),
                });
            }
            if a.portrait.is_some() {
                parts.push("has a portrait".to_string());
            }
            if a.logo.is_some() {
                parts.push("has a logo".to_string());
            }
            if !a.genres.is_empty() {
                parts.push(a.genres.join(", "));
            }
            if !a.aliases.is_empty() {
                parts.push(format!("also called {}", a.aliases.join(", ")));
            }
            if !a.members.is_empty() {
                parts.push(ui::plural(a.members.len(), "membership"));
            }
            if !a.discography.is_empty() {
                parts.push(ui::plural(a.discography.len(), "release"));
            }
            for (present, description) in [
                (a.wikidata.is_some(), "has a Wikidata link"),
                (a.discogs.is_some(), "has a Discogs link"),
                (a.homepage.is_some(), "has a homepage"),
            ] {
                if present {
                    parts.push(description.to_string());
                }
            }
            // The detail card prints the prose with its complete credit. This
            // short table cannot return an extract without that attribution.
            if let Some(prose) = &a.summary {
                parts.push(if prose.is_usable() {
                    "has a biography".to_string()
                } else {
                    "has an incomplete biography".to_string()
                });
            }
        }
        Facts::Release(r) => {
            if let Some(primary) = &r.primary_type {
                parts.push(primary.clone());
            }
            parts.extend(r.secondary_types.iter().cloned());
            if let Some(date) = &r.first_released {
                parts.push(date.clone());
            }
            if let Some(label) = &r.label {
                parts.push(label.clone());
            }
            if r.label.is_none()
                && let Some(label) = &r.label_mbid
            {
                parts.push(format!("label: {label}"));
            }
            if r.cover_art.is_some() {
                parts.push("has a cover".to_string());
            }
            if !r.credits.is_empty() {
                parts.push(ui::plural(r.credits.len(), "edition credit"));
            }
            if let Some(edition) = &r.edition_mbid {
                parts.push(format!("edition: {edition}"));
            }
        }
        Facts::Label(LabelFacts {
            logo,
            summary,
            wikidata,
            discogs,
            ..
        }) => {
            if let Some(url) = wikidata {
                parts.push(url.clone());
            }
            if let Some(url) = discogs {
                parts.push(url.clone());
            }
            if let Some(prose) = summary {
                parts.push(if prose.is_usable() {
                    "has a profile".to_string()
                } else {
                    "has an incomplete profile".to_string()
                });
            }
            if let Some(logo) = logo {
                parts.push(format!("logo: {}", logo.url));
            }
        }
    }
    match parts.is_empty() {
        // An answer holding nothing is a real answer, and printing an empty
        // cell would make it look like a missing row instead.
        true => ui::dim("nothing"),
        false => parts.join(" · "),
    }
}

/// Takes in a document written in the shape of `sources.json`.
fn import(args: &Args, path: &std::path::Path) -> Res {
    let Some(file) = args.value("import") else {
        return Err("--import expects a file: --import=<file.json>".into());
    };
    let text = aede_core::store::read_text(std::path::Path::new(file))
        .map_err(|e| format!("cannot read \"{file}\": {e}"))?;
    let value = aede_core::json::parse_unique_keys(&text)
        .map_err(|e| format!("\"{file}\" is not an unambiguous JSON document: {e}"))?;
    let incoming = sources::from_json(&value)?;

    let mut held = sources::load_all(path)?.unwrap_or_default();
    let (added, updated, decisions) = aede_core::portable_rules::merge_sources(&mut held, incoming);
    let changed = added != 0 || updated != 0 || decisions != 0;
    if changed {
        sources::save(&held, path)?;
    }

    println!("{}", ui::section("Imported"));
    println!(
        "{} {} added, {} updated, {} held",
        ui::green("→"),
        added,
        updated,
        held.records.len()
    );
    if decisions != 0 {
        println!("  {} imported", ui::plural(decisions, "decision"));
    }
    if changed {
        println!("  {}", ui::dim(&ui::literal(&path.display().to_string())));
    }
    Ok(())
}

/// Writes the layer out, in the shape `--import` reads.
///
/// The symmetry matters more than the feature: a store that can be filled and
/// not emptied out again is a store whose contents you have to trust somebody
/// else about. `aede notes --export` already draws the same round trip for
/// what the user writes.
fn export(args: &Args, path: &std::path::Path) -> Res {
    let held = sources::load_all(path)?.unwrap_or_default();
    if held.records.is_empty() && held.reviews.is_empty() && held.credit_exclusions.is_empty() {
        // Writing an empty document and reporting success would look like the
        // export worked and the layer was empty — two different things, and
        // the second is not what has just been established.
        return Err(
            "nothing has been fetched yet, so there is nothing to export.\n\
             aede sources --template --output=<file> writes a document you can fill in"
                .into(),
        );
    }
    super::export::emit(args, &sources::to_json(&held).to_string_pretty())
}

/// Writes a document with the right keys and nothing filled in.
///
/// The keys are the one thing a person cannot guess: they are how an entity
/// names itself — a normalised artist name, or an album's artist, title and
/// folder joined — and until something fetches, there is no way to see one.
/// Without this, the layer could be read and emptied but never filled by hand,
/// which makes it untestable by the person who most needs to test it.
///
/// Naming entities narrows it:
/// `aede sources --template --output=x.json "Kind of Blue"` writes that album
/// alone rather than a skeleton of the whole library.
fn template(args: &Args) -> Res {
    let catalog = load_catalog(args, aede_core::store::load_catalog_only)?;
    let source = args.value("source").unwrap_or(sources::MUSICBRAINZ);
    let wanted = &args.positionals;
    let out = aede_core::portable_rules::source_template(&catalog, source, wanted);
    if out.records.is_empty() {
        return Err(match wanted.is_empty() {
            true => "this catalog holds nothing to write a template for".to_string(),
            false => format!(
                "nothing in this catalog matches \"{}\"",
                args.positionals.join(" ")
            ),
        }
        .into());
    }

    super::export::emit(args, &sources::to_json(&out).to_string_pretty())?;
    // Only when it went to a file: a template printed to the terminal is on
    // screen, and telling somebody to import what they can see is noise.
    if args.value("output").is_some() {
        println!(
            "  {} {}",
            ui::plural(out.records.len(), "empty record"),
            ui::dim("— fill in what you want, then: aede sources --import=<file>")
        );
    }
    Ok(())
}

/// Drops what one source said, or everything.
fn forget(args: &Args, path: &std::path::Path) -> Res {
    let mut held = sources::load_all(path)?.unwrap_or_default();
    let before = held.records.len();
    let reviews_before = held.reviews.len();
    let exclusions_before = held.credit_exclusions.len();
    let decisions_before = reviews_before + exclusions_before;
    if before == 0 && decisions_before == 0 {
        println!("{}", ui::section("Sources"));
        println!("  {}", ui::dim("there was nothing to forget"));
        return Ok(());
    }

    let removed = match args.value("source") {
        Some(name) => {
            let gone = aede_core::maintenance::forget_sources(&mut held, Some(name));
            if gone == 0 && decisions_before == held.reviews.len() + held.credit_exclusions.len() {
                return Err(format!(
                    "no source named \"{name}\" — aede sources says which there are"
                )
                .into());
            }
            gone
        }
        None => aede_core::maintenance::forget_sources(&mut held, None),
    };

    println!("{}", ui::section("Forget sourced data"));
    println!(
        "  data: {}",
        ui::literal(&super::canonical(&data_dir(args)).display().to_string())
    );
    println!("  store: {}", ui::literal(&path.display().to_string()));
    println!(
        "  source: {}",
        ui::literal(args.value("source").unwrap_or("all sources"))
    );
    let mut table = Table::plain(2).align(1, Align::Right);
    table.push(vec!["Records to remove".into(), removed.to_string()]);
    table.push(vec![
        "Reviews to remove".into(),
        (reviews_before - held.reviews.len()).to_string(),
    ]);
    table.push(vec![
        "Credit exclusions to remove".into(),
        (exclusions_before - held.credit_exclusions.len()).to_string(),
    ]);
    print!("{}", table.render());
    println!(
        "  A new fetch cannot recreate personal decisions or manually authored source records. Keep a backup."
    );
    if !super::confirmed(args, "remove the selected source records and decisions")? {
        println!("  {}", ui::green("nothing was removed"));
        return Ok(());
    }
    sources::save(&held, path)?;
    println!(
        "{} {} removed, {} left",
        ui::green("→"),
        ui::plural(removed, "record"),
        held.records.len()
    );
    let decisions_removed = decisions_before - held.reviews.len() - held.credit_exclusions.len();
    if decisions_removed > 0 {
        println!("  {} removed", ui::plural(decisions_removed, "decision"));
    }
    println!("  {}", ui::dim(&ui::literal(&path.display().to_string())));
    Ok(())
}

// --------------------------------------------------------------------------
// Shown beside the tags, on the entity pages
// --------------------------------------------------------------------------

/// The block an entity page prints when a source has said something about it.
///
/// One function called from every page rather than one block written per page:
/// what a source says has to read the same way on an album and on an artist,
/// and a rule copied into four pages is a rule that will be right in three of
/// them.
///
/// Silent when nothing was fetched. A page that announced an empty section for
/// a feature nobody has used yet would be noise on every album in the library.
pub fn panel_for(args: &Args, catalog: &Catalog, kind: EntityKind, id: Id) {
    let Ok(held) = super::sources_held(args) else {
        return;
    };
    panel_for_held(catalog, kind, id, &held, false);
}

fn biography_notice(
    catalog: &Catalog,
    held: &Sources,
    record: &SourceRecord,
    prose: &sources::Prose,
) -> Option<String> {
    let reviewed_provider = record.source == aede_core::wikipedia::SOURCE
        || (record.source == aede_core::discogs::SOURCE
            && matches!(&record.facts, Facts::Label(_)));
    if !reviewed_provider {
        return None;
    }
    let review = held.review_for(record).map(|review| review.decision);
    let legacy_mismatch = review.is_none()
        && record.source == aede_core::wikipedia::SOURCE
        && matches!(record.facts, Facts::Artist(_))
        && aede_core::places::musicbrainz_artist_claim(catalog, held, &record.entity())
            .filter(|claim| claim.key != record.key)
            .is_some_and(|claim| {
                claim
                    .entity()
                    .resolve(catalog)
                    .and_then(|id| catalog.artist(id))
                    .is_some_and(|artist| {
                        aede_core::places::artist_claim_is_trusted(catalog, held, artist, claim)
                    })
                    && held.contradicts_linked_identity_with(catalog, record, claim)
            });
    if !legacy_mismatch && held.is_trusted(catalog, record) {
        return None;
    }
    let status = if legacy_mismatch
        || (review.is_none() && held.contradicts_linked_identity(catalog, record))
    {
        "linked identity changed".to_owned()
    } else {
        super::source_status(record.confidence, review, false)
    };
    Some(format!(
        "{} biography retained ({status}) · {}",
        record.source,
        prose.credit(),
    ))
}

/// The label page may deliberately show its retained Discogs profile when
/// offline or when a refresh failed. Other pages use the filtered loader.
pub fn panel_for_held(
    catalog: &Catalog,
    kind: EntityKind,
    id: Id,
    held: &Sources,
    refresh_failed: bool,
) {
    let Some(entity) = EntityRef::of(catalog, kind, id) else {
        return;
    };
    let records: Vec<&SourceRecord> = held.about(&entity).collect();
    if records.is_empty() {
        return;
    }

    println!("{}", ui::section("What sources say"));

    // Prose first, and outside the table. A paragraph does not fit a column,
    // and it is the one thing here meant to be read rather than compared with
    // a tag — there is nothing in a file to compare it against.
    for record in &records {
        let prose = match &record.facts {
            Facts::Artist(artist) => artist.summary.as_ref(),
            Facts::Label(label) => label.summary.as_ref(),
            _ => None,
        };
        if let Some(prose) = prose {
            if !prose.is_usable() {
                let notice = format!(
                    "{} biography retained with missing text or attribution",
                    record.source
                );
                println!("  {}", ui::dim(&ui::literal(&notice)));
                continue;
            }
            if let Some(notice) = biography_notice(catalog, held, record, prose) {
                println!("  {}", ui::dim(&ui::literal(&notice)));
                continue;
            }
            if record.source == aede_core::discogs::SOURCE
                && (refresh_failed
                    || !aede_core::discogs::fresh(
                        record.fetched_at,
                        aede_core::clock::now_seconds(),
                    ))
            {
                println!(
                    "  {}",
                    ui::yellow(
                        "Stored Discogs profile: update needed; the latest version could not be confirmed."
                    )
                );
            }
            let display = if record.source == aede_core::discogs::SOURCE {
                aede_core::discogs::render_profile(
                    &prose.text,
                    &Default::default(),
                    &Default::default(),
                )
            } else {
                prose.text.clone()
            };
            let lines = if record.source == aede_core::discogs::SOURCE {
                discogs_profile_lines(&display, 72)
            } else {
                ui::wrap(&ui::literal(&display), 72)
            };
            for line in lines {
                if line.is_empty() {
                    println!();
                } else {
                    println!("  {line}");
                }
            }
            if record.source == aede_core::discogs::SOURCE {
                println!(
                    "  {}",
                    ui::dim(
                        "Discogs profile: original text (usually English; no French translation supplied)"
                    )
                );
                println!(
                    "  {}",
                    ui::dim(&ui::literal(&format!(
                        "Data provided by Discogs. {} — CC0",
                        prose.url
                    )))
                );
                println!(
                    "  {}",
                    ui::dim(
                        "This application uses Discogs’ API but is not affiliated with, sponsored or endorsed by Discogs. ‘Discogs’ is a trademark of Zink Media, LLC."
                    )
                );
                println!(
                    "  {}",
                    ui::dim(&ui::literal(&format!(
                        "aede label \"{}\" checks this profile whenever the page opens",
                        record.key
                    )))
                );
            } else {
                println!("  {}", ui::dim(&ui::literal(&prose.credit())));
                println!(
                    "  {}",
                    ui::dim(&ui::literal(&format!(
                        "aede fetch --summaries --full --lang=<code> \"{}\" asks for another",
                        record.key
                    )))
                );
            }
            println!();
        }
    }

    let mut table = Table::new(&["Source", "Field", "Says", "Your tags"]).limit(2, 34);

    for record in &records {
        let age = ui::since(record.fetched_at);
        let attribution = format!(
            "{} · {} · {age}",
            record.source,
            super::source_status(
                record.confidence,
                held.review_for(record).map(|review| review.decision),
                held.is_trusted(catalog, record),
            )
        );
        for (field, theirs, verdict) in compared(catalog, &entity, &record.facts) {
            table.push(vec![
                attribution.clone(),
                field.to_string(),
                theirs,
                // The verdict is the point of the column: a value that matches
                // the tags is not the same news as one that contradicts them,
                // and neither is one the tags say nothing about.
                match verdict {
                    Some(Verdict::Agrees) => ui::green("matches your tags").to_string(),
                    Some(Verdict::Differs { yours, .. }) => ui::yellow(&yours).to_string(),
                    // The tags could have answered and did not.
                    Some(Verdict::NothingToCompare) => ui::dim("nothing in your tags").to_string(),
                    // There is no tag for this at all — an artist's country is
                    // not something the files have an opinion about. Saying
                    // "nothing in your tags" would suggest they were expected
                    // to, and send the reader looking for a field to fill.
                    None => String::new(),
                },
            ]);
        }
    }
    // A source that was asked and holds nothing is not an empty table. The
    // distinction is the one this whole layer exists to keep — "checked, and
    // it knows nothing" against "never checked" — and a table rendering
    // "(no results)" says neither of them.
    if table.is_empty() {
        for record in &records {
            // A record whose only content is the paragraph just printed has
            // no row here, and saying it "holds nothing" directly under its
            // own text would be plainly false.
            if matches!(&record.facts, Facts::Artist(a) if a.summary.is_some())
                || matches!(&record.facts, Facts::Label(l) if l.summary.is_some())
            {
                continue;
            }
            println!(
                "  {}",
                ui::dim(&ui::literal(&format!(
                    "{} was asked and holds nothing about this ({})",
                    record.source,
                    ui::since(record.fetched_at)
                )))
            );
        }
        whence(&records);
        return;
    }

    print!("{}", table.render());
    whence(&records);
    println!(
        "{}",
        ui::dim("  beside your tags, never on top of them — aede sources --forget removes them")
    );
}

/// Discogs separates identity notes from the biography with hard line breaks.
/// Wrap each source line independently and apply emphasis after measuring it,
/// so terminal escape sequences do not count toward the available width.
fn discogs_profile_lines(text: &str, width: usize) -> Vec<String> {
    text.lines()
        .flat_map(|line| {
            if line.trim().is_empty() {
                return vec![String::new()];
            }
            let label_code = line
                .trim_start()
                .to_ascii_lowercase()
                .starts_with("label code:");
            ui::wrap(&ui::literal(line), width)
                .into_iter()
                .map(|line| if label_code { ui::bold(&line) } else { line })
                .collect()
        })
        .collect()
}

/// Where each of these answers came from, as an address a reader can follow.
///
/// **The identifier was stored and never shown**, which is the one thing a
/// reader needs to check anything by hand: to open the page, to ask the service
/// the same question, or to correct the data at its source. Asked for the
/// MusicBrainz identifier of an artist, there was nowhere in this program to
/// find it — and the nearest thing on screen was the Wikidata link, which is a
/// different identifier that looks enough like an answer to waste an afternoon.
///
/// Printed as the URL rather than the bare identifier: the identifier is inside
/// it, so it can still be copied for a query, and the page it opens is where a
/// wrong type or a missing date is actually fixed — for everybody, not just
/// here.
fn whence(records: &[&SourceRecord]) {
    for record in records {
        if let Some(address) = address_of(record) {
            println!(
                "  {}",
                ui::dim(&ui::literal(&format!("{}: {address}", record.source)))
            );
        }
    }
}

/// Where one record's answer can be looked at, or its bare identifier.
///
/// Split from the printing so the decision is testable: which path a
/// MusicBrainz album takes is the sort of thing that is wrong once and then
/// wrong for a year, because a link that 404s looks like the service's fault.
pub(super) fn address_of(record: &SourceRecord) -> Option<String> {
    let id = record.source_id.as_deref()?;
    let kind = match record.facts.kind() {
        EntityKind::Artist => "artist",
        // Album snapshots normally name the group. A lookup without a group
        // instead retains the edition ID in both fields — see
        // `musicbrainz::release`. Do not send that fallback to the group route.
        EntityKind::Release
            if matches!(
                record.musicbrainz_release_identity(),
                Some(aede_core::sources::MusicBrainzReleaseIdentity::Edition(_))
            ) =>
        {
            "release"
        }
        EntityKind::Release => "release-group",
        EntityKind::Label => "label",
        // Other entity kinds have no known MusicBrainz URL here.
        _ => return Some(id.to_string()),
    };
    Some(match record.source.as_str() {
        sources::MUSICBRAINZ => format!("https://musicbrainz.org/{kind}/{id}"),
        aede_core::discogs::SOURCE if kind == "label" => {
            format!("https://www.discogs.com/label/{id}")
        }
        "wikipedia" => format!("https://www.wikidata.org/wiki/{id}"),
        // A source this build knows nothing about still has an identifier, and
        // the identifier is the useful half. Inventing an address for it would
        // be worse than showing none.
        _ => id.to_string(),
    })
}

/// The first value of a tag on any file credited to this artist.
///
/// A genre lives on the tracks, not on the artist, so "what do my files call
/// this artist" is answered by the files they appear on.
/// What one track's own file says under a tag.
///
/// Its own file, not its release's: a fingerprint answers for one recording,
/// and comparing it with an album-level tag would put the wrong two things
/// side by side.
fn tags_of_track(catalog: &Catalog, entity: &EntityRef, tag: &str) -> Vec<String> {
    let Some(id) = entity.resolve(catalog) else {
        return Vec::new();
    };
    catalog
        .track(id)
        .and_then(|track| catalog.file(track.file_id))
        .and_then(|file| file.tags.get(tag))
        .cloned()
        .unwrap_or_default()
}

fn tags_of_artist(catalog: &Catalog, entity: &EntityRef, tag: &str) -> Vec<String> {
    let Some(id) = entity.resolve(catalog) else {
        return Vec::new();
    };
    // **Every** value, not the first: a genre tag holds a list, whether the
    // file writes it as several values or as one string with commas in it.
    // Reading only the first turned "Rock, Pop" into "Rock" on some files and
    // reported a disagreement with a genre the tags do carry.
    catalog
        .tracks_of_artist(id)
        .into_iter()
        .filter_map(|t| catalog.track(t))
        .find_map(|t| {
            catalog
                .file(t.file_id)
                .map(|f| f.tags.get(tag).cloned().unwrap_or_default())
                .filter(|values: &Vec<String>| !values.is_empty())
        })
        .unwrap_or_default()
}

/// Each field a record carries, with the tag it can be judged against.
///
/// `None` where the catalog holds no counterpart at all: an artist's country
/// is not something the tags have an opinion about, and printing "nothing in
/// your tags" against it would suggest the tags were expected to.
fn compared(
    catalog: &Catalog,
    entity: &EntityRef,
    facts: &Facts,
) -> Vec<(&'static str, String, Option<Verdict>)> {
    let mut rows: Vec<(&'static str, String, Option<Verdict>)> = Vec::new();
    match facts {
        Facts::Track(t) => {
            // Compared with the tags, which is the whole use of this: a file
            // whose audio and whose tags disagree is what fingerprinting is
            // for, and the panel is where the two sit side by side.
            if !t.artists.is_empty() {
                rows.push((
                    "heard artist",
                    t.artists.join(", "),
                    Some(sources::verdict_set(
                        &t.artists,
                        &tags_of_track(catalog, entity, "artist"),
                    )),
                ));
            }
            if let Some(title) = &t.title {
                rows.push((
                    "heard title",
                    title.clone(),
                    Some(sources::verdict(
                        title,
                        tags_of_track(catalog, entity, "title")
                            .first()
                            .map(String::as_str),
                    )),
                ));
            }
            for (field, value) in [("heard on", &t.album), ("recording", &t.recording)] {
                if let Some(value) = value {
                    rows.push((field, value.clone(), None));
                }
            }
            for work in &t.works {
                rows.push(("work", format!("{} ({})", work.title, work.mbid), None));
                for credit in &work.credits {
                    rows.push(("work credit", credit_summary(credit), None));
                }
            }
            for credit in &t.credits {
                rows.push(("recording credit", credit_summary(credit), None));
            }
            if let Some(score) = t.score {
                // Shown, never hidden behind a threshold: a reader deciding
                // whether to believe this needs the number the service gave,
                // and a program that quietly dropped the weak matches would
                // be making that decision for them.
                rows.push((("how sure"), format!("{score}%"), None));
            }
        }
        Facts::Artist(a) => {
            // "country" was wrong: MusicBrainz calls this an *area*, and an
            // area is a country, a city or a region — "Seattle" is a valid
            // answer. "from" is true of all three.
            //
            // "known as" was wrong too, and worse: `disambiguation` is written
            // to separate two artists who share a name, not to describe one,
            // which is how a perfectly correct answer came out as
            // "known as: the band".
            for (field, value) in [
                ("type", &a.kind),
                ("from", &a.area),
                ("country code", &a.country_code),
                ("formed", &a.began),
                ("ended", &a.ended),
                ("note", &a.disambiguation),
                ("wikidata", &a.wikidata),
                ("discogs", &a.discogs),
                ("homepage", &a.homepage),
            ] {
                if let Some(value) = value {
                    rows.push((field, value.clone(), None));
                }
            }
            if !a.genres.is_empty() {
                // Beside the genre tag, never over it: the last column is what
                // your files say, and these two answers are both allowed to
                // exist.
                //
                // Compared as **sets**, which the first version did not do: it
                // took MusicBrainz's top genre and compared it, as a string, to
                // the whole tag. `pop` against `Rock, Pop` came out as a
                // disagreement, when the tag plainly says pop. Genres are not
                // exclusive and the two sides are not answering at the same
                // granularity — one is what a crowd voted, the other is what
                // one person typed — so a shared name is agreement.
                let theirs = a.genres.join(", ");
                let yours = tags_of_artist(catalog, entity, "genre");
                let verdict = aede_core::sources::verdict_set(&a.genres, &yours);
                rows.push(("genres", theirs, Some(verdict)));
            }
            if !a.aliases.is_empty() {
                rows.push(("also called", a.aliases.join(", "), None));
            }
            if !a.members.is_empty() {
                rows.push((
                    "memberships",
                    ui::plural(a.members.len(), "membership"),
                    None,
                ));
            }
            if !a.discography.is_empty() {
                rows.push((
                    "discography",
                    ui::plural(a.discography.len(), "release"),
                    None,
                ));
            }
            // Shown even when there is no end date, because that is the case
            // it answers: a band with no end may have never stopped, or may
            // be one nobody filled in, and the reader cannot tell otherwise.
            if let Some(active) = a.active {
                rows.push((
                    "status",
                    match active {
                        true => "still active".to_string(),
                        false => "ended".to_string(),
                    },
                    None,
                ));
            }
            // No verdict to compare it with — a tag has no field for a
            // picture — so this is shown, not judged, the same as the
            // discography and the members above it.
            if let Some(picture) = &a.portrait {
                rows.push(("portrait", picture.url.clone(), None));
            }
            if let Some(picture) = &a.logo {
                rows.push(("logo", picture.url.clone(), None));
            }
        }
        Facts::Release(r) => {
            let release = entity.resolve(catalog).and_then(|id| catalog.release(id));

            if let Some(primary) = &r.primary_type {
                let mut shown = primary.clone();
                if !r.secondary_types.is_empty() {
                    shown = format!("{shown} · {}", r.secondary_types.join(" · "));
                }
                rows.push((
                    "release type",
                    shown,
                    Some(release.map_or(Verdict::NothingToCompare, |edition| {
                        sources::verdict_release_type(catalog, edition, primary).0
                    })),
                ));
            } else if !r.secondary_types.is_empty() {
                rows.push(("release type", r.secondary_types.join(" · "), None));
            }
            if let Some(date) = &r.first_released {
                let yours = release.and_then(|edition| edition.date.as_deref());
                rows.push((
                    "first released",
                    date.clone(),
                    Some(sources::verdict_date(date, yours)),
                ));
            }
            if let Some(label) = &r.label {
                rows.push((
                    "label",
                    label.clone(),
                    Some(release.map_or(Verdict::NothingToCompare, |edition| {
                        sources::verdict_release_label(catalog, edition, label)
                    })),
                ));
            }
            for (field, value) in [
                ("label ID", &r.label_mbid),
                ("edition", &r.edition_mbid),
                ("cover", &r.cover_art),
            ] {
                if let Some(value) = value {
                    rows.push((field, value.clone(), None));
                }
            }
            for credit in &r.credits {
                rows.push(("edition credit", credit_summary(credit), None));
            }
        }
        // Label links and artwork have no audio-tag counterpart to judge.
        Facts::Label(label) => {
            if let Some(url) = &label.wikidata {
                rows.push(("wikidata", url.clone(), None));
            }
            if let Some(url) = &label.discogs {
                rows.push(("discogs", url.clone(), None));
            }
            if let Some(picture) = &label.logo {
                rows.push(("logo", picture.url.clone(), None));
            }
        }
    }
    rows
}

fn credit_summary(credit: &sources::CreditLink) -> String {
    let credited = credit
        .credited_as
        .as_deref()
        .filter(|name| *name != credit.artist_name)
        .map(|name| format!(" as {name}"))
        .unwrap_or_default();
    let attributes = credit
        .attributes
        .iter()
        .map(|attribute| {
            attribute
                .credited_as
                .as_deref()
                .or(attribute.value.as_deref())
                .unwrap_or(&attribute.name)
                .to_string()
        })
        .collect::<Vec<_>>();
    let details = match attributes.is_empty() {
        true => String::new(),
        false => format!(" ({})", attributes.join(", ")),
    };
    format!(
        "{} — {}{credited}{details}",
        credit.role, credit.artist_name
    )
}

// Its own file from the start: this module is long enough that the tests would
// double it. `#[path]` keeps them a child module, so they still see what is
// private here.
#[cfg(test)]
#[path = "sources_tests.rs"]
mod tests;
