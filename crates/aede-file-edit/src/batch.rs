//! Bound a reviewed selection and separate staging from ordered publication.
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

pub const MAX_FILES: usize = 256;

/// The caller resolves canonical paths and verifies the revision at publication.
/// Items may hold staged files or lightweight approvals for regenerating them.
pub struct Batch<T> {
    expected: usize,
    paths: BTreeSet<PathBuf>,
    items: Vec<T>,
}

impl<T> Batch<T> {
    pub fn new(expected: usize) -> Result<Self, String> {
        if !(1..=MAX_FILES).contains(&expected) {
            return Err(format!("review and confirm 1 to {MAX_FILES} file changes"));
        }
        Ok(Self {
            expected,
            paths: BTreeSet::new(),
            items: Vec::with_capacity(expected),
        })
    }

    /// Reject duplicate targets before invoking the (potentially expensive) writer.
    pub fn stage(
        &mut self,
        path: &Path,
        prepare: impl FnOnce() -> Result<T, String>,
    ) -> Result<(), String> {
        if self.items.len() >= self.expected {
            return Err("too many files in batch".into());
        }
        if self.paths.contains(path) {
            return Err("duplicate file in batch".into());
        }
        let item = prepare()?;
        self.paths.insert(path.to_owned());
        self.items.push(item);
        Ok(())
    }

    /// Consume the entire preflight. Stop on the first failure without attempting
    /// to undo earlier publications or touching later targets.
    pub fn publish(self, mut publish: impl FnMut(T) -> Result<(), String>) -> Result<(), String> {
        if self.items.len() != self.expected {
            return Err("incomplete batch preflight".into());
        }
        for item in self.items {
            publish(item)?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "batch_tests.rs"]
mod tests;
