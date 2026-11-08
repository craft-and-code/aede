//! Explicit selective forgetting of retained evidence; never removes music, reports or integrity references.
use crate::{analysis::FileAnalysis, model::Catalog, sources::Sources};
use std::collections::BTreeSet;
/// Whether an analysis belongs to an explicitly selected source and optional folder scope.
pub fn analysis_selected(record: &FileAnalysis, source: Option<&str>, folders: &[String]) -> bool {
    !source.is_some_and(|s| record.source != s)
        && (folders.is_empty()
            || folders
                .iter()
                .any(|f| crate::text::is_under(&record.path, f)))
}
/// Read-only entry describing exactly one retained item to forget.
#[derive(Clone, Debug, serde::Serialize)]
pub struct Item {
    /// Source/provider attribution.
    pub source: String,
    /// Exact source entity or imported file path.
    pub subject: String,
    /// source, review, credit_exclusion or analysis.
    pub kind: &'static str,
}
/// Enumerate source assertions and their decisions without mutating them.
pub fn source_items(held: &Sources, source: Option<&str>) -> Vec<Item> {
    let mut items = Vec::new();
    for record in &held.records {
        if source.is_none_or(|s| record.source == s) {
            items.push(Item {
                source: record.source.clone(),
                subject: record.entity().to_token(),
                kind: "source",
            });
        }
    }
    for review in &held.reviews {
        if source.is_none_or(|s| review.source == s) {
            items.push(Item {
                source: review.source.clone(),
                subject: review.entity.to_token(),
                kind: "review",
            });
        }
    }
    for decision in &held.credit_exclusions {
        if source.is_none_or(|s| decision.relation.provenance == s) {
            items.push(Item {
                source: decision.relation.provenance.clone(),
                subject: format!(
                    "{} → {} · {}",
                    decision.relation.source.to_token(),
                    decision.relation.target.to_token(),
                    decision.relation.kind
                ),
                kind: "credit_exclusion",
            });
        }
    }
    items
}
/// Enumerate imported analyses; pending means their exact path has no current catalogue file.
pub fn analysis_items(catalog: &Catalog, source: Option<&str>, pending: bool) -> Vec<Item> {
    let known: BTreeSet<_> = catalog.files.iter().map(|f| f.path.as_str()).collect();
    catalog
        .analyses
        .iter()
        .filter(|a| {
            analysis_selected(a, source, &[]) && (!pending || !known.contains(a.path.as_str()))
        })
        .map(|a| Item {
            source: a.source.clone(),
            subject: a.path.clone(),
            kind: "analysis",
        })
        .collect()
}
/// Apply the same explicit predicate used by the preview. Caller holds the metadata writer lock.
pub fn forget_analyses(
    catalog: &mut Catalog,
    source: Option<&str>,
    pending: bool,
    folders: &[String],
) -> usize {
    let known: BTreeSet<_> = catalog.files.iter().map(|f| f.path.clone()).collect();
    let before = catalog.analyses.len();
    catalog.analyses.retain(|a| {
        !(analysis_selected(a, source, folders) && (!pending || !known.contains(&a.path)))
    });
    before - catalog.analyses.len()
}

/// Forget a complete attributed layer, including its reviews and individual credit exclusions.
pub fn forget_sources(held: &mut Sources, source: Option<&str>) -> usize {
    match source {
        Some(name) => held.forget(name),
        None => {
            let count = held.records.len();
            held.records.clear();
            held.reviews.clear();
            held.credit_exclusions.clear();
            count
        }
    }
}
#[cfg(test)]
#[path = "maintenance_tests.rs"]
mod tests;
