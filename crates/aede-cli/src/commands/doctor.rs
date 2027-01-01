//! The `doctor` command: what is wrong with the library.

use aede_core::doctor::{self, Issue, IssueKind, Severity};
use aede_core::json::Json;

use super::{Res, announce_window, data_dir, load};
use crate::args::Args;
use crate::ui::{self, Align, Table};

pub fn show_doctor(args: &Args) -> Res {
    let window = args.window(aede_doctor::DEFAULT_LIMIT)?;
    let severity = args
        .value("severity")
        .map(|value| {
            Severity::parse(value)
                .ok_or_else(|| format!("--severity takes error, warning or info: got \"{value}\""))
        })
        .transpose()?;
    let catalog = load(args)?;
    let sources = super::sources_held(args)?;
    let mut issues = doctor::diagnose(&catalog, &sources);
    let mut user =
        aede_core::user::load(&aede_core::user::user_path(&data_dir(args)))?.unwrap_or_default();
    user.relation_annotations
        .retain(|annotation| annotation.owner == aede_core::user::LOCAL_USER);
    issues.extend(doctor::orphaned_relation_annotations(
        &catalog, &sources, &user,
    ));
    let report = aede_doctor::Report::new(issues, severity);
    let details = report.page(window.offset, window.limit);
    if args.has("json") {
        println!("{}", issues_to_json(details).to_string_pretty());
        return Ok(());
    }

    let summary = report.summary();
    println!("{}", ui::section("Diagnosis"));
    if report.total() == 0 {
        let message = if args.has("severity") {
            "No issue found at this severity."
        } else {
            "No issue found."
        };
        println!("  {}", ui::green(message));
        print_integrity_coverage(&catalog);
        print_waiting_analyses(&catalog);
        return Ok(());
    }
    for (severity, count) in &summary {
        let line = ui::plural(*count, severity.label());
        let coloured = match severity {
            Severity::Error => ui::red(&line),
            Severity::Warning => ui::yellow(&line),
            Severity::Info => ui::dim(&line),
        };
        println!("  {coloured}");
    }

    // Grouping by kind: a damaged library produces thousands of lines, so the
    // summary comes first.
    println!("{}", ui::section("By issue type"));
    let mut t = Table::new(&["Issue", "Count"]).align(1, Align::Right);
    for (label, count) in report.categories() {
        t.push(vec![label.to_string(), count.to_string()]);
    }
    print!("{}", t.render());

    println!("{}", ui::section("Details"));
    for issue in details {
        let mark = match issue.severity() {
            Severity::Error => ui::red("✗"),
            Severity::Warning => ui::yellow("!"),
            Severity::Info => ui::dim("·"),
        };
        println!(
            "  {mark} {} — {}",
            ui::bold(issue.kind.label()),
            ui::literal(&issue.detail)
        );
        for file in issue.files.iter().take(4) {
            println!("      {}", ui::dim(&ui::literal(file)));
        }
        if issue.files.len() > 4 {
            println!(
                "      {}",
                ui::dim(&format!("… and {} more", issue.files.len() - 4))
            );
        }
    }
    println!();
    announce_window(window, report.total(), "issue");
    print_integrity_coverage(&catalog);
    print_waiting_analyses(&catalog);
    Ok(())
}

fn issues_to_json(issues: &[Issue]) -> Json {
    Json::Arr(
        issues
            .iter()
            .map(|i| {
                let mut o = Json::obj();
                let kind = match i.kind {
                    // Retain the established JSON discriminator after relabelling the report.
                    IssueKind::SameAudio => "the same audio",
                    kind => kind.label(),
                };
                o.set("type", kind.into());
                o.set("severity", i.severity().label().into());
                o.set("detail", i.detail.clone().into());
                o.set(
                    "files",
                    Json::Arr(i.files.iter().map(|f| Json::Str(f.clone())).collect()),
                );
                o
            })
            .collect(),
    )
}

/// Report stored checksum coverage. Repeating the check only helps when no verdict is held.
fn print_integrity_coverage(catalog: &aede_core::model::Catalog) {
    use aede_core::audit::integrity::Verdict;
    let (mut unverified, mut unsupported) = (0, 0);
    for file in &catalog.files {
        match file.integrity.as_ref().map(|record| &record.verdict) {
            None => unverified += 1,
            Some(Verdict::NothingToCheck) => unsupported += 1,
            Some(Verdict::Intact | Verdict::Damaged { .. }) => {}
        }
    }
    if unverified > 0 {
        println!(
            "  {}",
            ui::dim(&format!(
                "{} not verified — run aede check",
                ui::plural(unverified, "file")
            ))
        );
    }
    if unsupported > 0 {
        println!(
            "  {}",
            ui::dim(&format!(
                "{} without a supported checksum",
                ui::plural(unsupported, "file")
            ))
        );
    }
}

/// Says how many imported analyses describe files the catalog does not hold.
///
/// They are not lost and they are not a defect: they are waiting for the folder
/// they name to be scanned. Saying so is the difference between "waiting" and
/// "swallowed without a word".
fn print_waiting_analyses(catalog: &aede_core::model::Catalog) {
    let waiting = catalog.pending_analyses();
    if waiting == 0 {
        return;
    }
    println!(
        "  {}",
        ui::dim(&format!(
            "{} waiting for the folders they name to be scanned",
            ui::plural(waiting, "imported analysis")
        ))
    );
}
