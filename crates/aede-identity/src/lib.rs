//! Resolve spellings without joining people through a shared name.
//! Hosts choose the normalisation, identity key and strength of the evidence.
#![forbid(unsafe_code)]

use std::{borrow::Borrow, collections::HashMap, hash::Hash};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Match<I> {
    Missing,
    Unique(I),
    Ambiguous,
}

impl<I> Match<I> {
    pub fn unique(self) -> Option<I> {
        match self {
            Self::Unique(id) => Some(id),
            _ => None,
        }
    }
}

/// A canonical spelling takes precedence over all aliases, independent of
/// insertion order. Multiple observations for one ID still count only once.
pub struct Names<K, I> {
    canonical: HashMap<K, Match<I>>,
    aliases: HashMap<K, Match<I>>,
}

impl<K, I> Default for Names<K, I> {
    fn default() -> Self {
        Self {
            canonical: HashMap::new(),
            aliases: HashMap::new(),
        }
    }
}

impl<K: Eq + Hash, I: Copy + Eq> Names<K, I> {
    pub fn canonical(&mut self, key: K, id: I) {
        Self::claim(&mut self.canonical, key, id);
    }

    pub fn alias(&mut self, key: K, id: I) {
        Self::claim(&mut self.aliases, key, id);
    }

    fn claim(map: &mut HashMap<K, Match<I>>, key: K, id: I) {
        let retained = map.entry(key).or_insert(Match::Unique(id));
        if *retained != Match::Unique(id) {
            *retained = Match::Ambiguous;
        }
    }

    pub fn resolve<Q>(&self, key: &Q) -> Match<I>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        self.canonical
            .get(key)
            .or_else(|| self.aliases.get(key))
            .copied()
            .unwrap_or(Match::Missing)
    }
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
