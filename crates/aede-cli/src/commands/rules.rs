//! Portable personal corrections and decisions.
//!
//! A backup preserves everything. A rules bundle is deliberately narrower:
//! the small set of human decisions that can be replayed on another catalog
//! without copying listening history or re-fetched biographies and artwork.

use aede_core::{sources, user};

use super::{Res, data_dir};
use crate::args::Args;
use crate::ui::{self, Table};

/// Lists, exports, or imports reproducible personal rules.
pub fn rules(args: &Args) -> Res {
    if args.has("export") && args.has("import") {
        return Err("--export and --import ask for opposite operations".into());
    }
    if args.value("output").is_some() && !args.has("export") {
        return Err("--output means nothing without --export on rules".into());
    }
    let directory = data_dir(args);
    let user_path = user::user_path(&directory);
    let sources_path = sources::sources_path(&directory);
    let mut personal = user::load(&user_path)?.unwrap_or_default();
    let mut evidence = sources::load_all(&sources_path)?.unwrap_or_default();

    if args.has("export") {
        return export(args, &personal, &evidence);
    }
    if let Some(path) = args.value("import") {
        aede_core::copy::validate_source(std::path::Path::new(path))?;
        let text = std::fs::read_to_string(path)
            .map_err(|error| format!("cannot read \"{path}\": {error}"))?;
        let root = aede_core::json::parse(&text)
            .map_err(|error| format!("\"{path}\" is not JSON: {error}"))?;
        let (incoming_user, incoming_sources) = aede_core::portable_rules::parse(&root)?;
        // Check both stores before the first write. This avoids applying half
        // a bundle when an existing destination is a link or special file.
        std::fs::create_dir_all(&directory)?;
        let base = directory.canonicalize()?;
        for name in [user::USER_FILE, sources::SOURCES_FILE] {
            aede_core::copy::validate_destination(&base, std::path::Path::new(name))?;
        }

        let report = user::merge(&mut personal, incoming_user);
        let (added, updated, decisions) =
            aede_core::portable_rules::merge_sources(&mut evidence, incoming_sources);
        let source_changes = added + updated + decisions;
        user::save(&personal, &user_path)?;
        sources::save(&evidence, &sources_path)?;
        println!(
            "{} {} added, {} updated, {} kept, {}, {} source decisions imported",
            ui::green("→"),
            report.added,
            report.updated,
            report.kept,
            ui::plural(report.collections, "collection"),
            source_changes
        );
        return Ok(());
    }

    print_summary(&personal, &evidence);
    Ok(())
}

fn export(args: &Args, personal: &user::UserData, evidence: &sources::Sources) -> Res {
    let root = aede_core::portable_rules::to_json(personal, evidence);
    super::export::emit(args, &root.to_string_pretty())
}

fn print_summary(personal: &user::UserData, evidence: &sources::Sources) {
    let accepted = evidence
        .reviews
        .iter()
        .filter(|review| review.decision == sources::ReviewDecision::Accepted)
        .count();
    let rejected = evidence.reviews.len().saturating_sub(accepted);
    let manual = evidence
        .records
        .iter()
        .filter(|record| record.source == "manual")
        .count();
    println!("{}", ui::section("Personal rules"));
    let mut table = Table::new(&["Rule", "Count"]);
    for (name, count) in [
        ("accepted source identities", accepted),
        ("rejected source identities", rejected),
        ("manual source records", manual),
        ("artist filing rules", personal.same_artist.len()),
        ("missing releases set aside", personal.set_aside.len()),
        ("relation annotations", personal.relation_annotations.len()),
        ("excluded credits", evidence.credit_exclusions.len()),
        ("saved queries", personal.collections.len()),
    ] {
        table.push(vec![name.into(), count.to_string()]);
    }
    print!("{}", table.render());
    println!(
        "  {}",
        ui::dim("aede rules --export --output=rules.json makes these decisions portable")
    );
}
