//! Shared operations on owner-scoped, normalized filing statements.
#![forbid(unsafe_code)]
use std::collections::{HashMap, HashSet};

/// Both incoming and outgoing links matter when checking identity conflicts.
/// Multiple aliases may have resolved to the same canonical spelling.
#[derive(Default)]
pub struct Links<'a>(HashMap<&'a str, Vec<&'a str>>);

impl<'a> Links<'a> {
    pub fn connect(&mut self, from: &'a str, to: &'a str) {
        self.0.entry(from).or_default().push(to);
        self.0.entry(to).or_default().push(from);
    }

    /// Include isolated endpoints, as well as both sides of a proposed join.
    pub fn component(&self, from: &'a str, to: &'a str) -> Vec<&'a str> {
        let mut pending = vec![to, from];
        let mut seen = HashSet::new();
        let mut keys = Vec::new();
        while let Some(key) = pending.pop() {
            if seen.insert(key) {
                keys.push(key);
                if let Some(neighbors) = self.0.get(key) {
                    pending.extend(neighbors.iter().copied());
                }
            }
        }
        keys
    }
}

/// Check every intermediate destination. A cycle has no preferred end.
/// Aède can still recognize an already applied cycle in a legacy catalogue.
pub fn destination<'a>(
    mut key: &'a str,
    mut next: impl FnMut(&'a str) -> Option<&'a str>,
) -> Option<&'a str> {
    let mut seen = HashSet::new();
    while seen.insert(key) {
        match next(key) {
            Some(target) => key = target,
            None => return Some(key),
        }
    }
    None
}

/// Only human statements travel in a rules bundle. Provider observations
/// belong in the application's separate evidence export.
pub fn portable_source(source: &str) -> bool {
    source == "manual"
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
