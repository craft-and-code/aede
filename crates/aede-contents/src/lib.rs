//! Ordered navigation shared by audio tracks and book chapters.
use aede_query::SearchText;

/// How the title lookup reached its results.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TitleMatch {
    /// The titles are the given one, up to normalization.
    Exact,
    /// No title matched, so the ones containing the text were returned.
    Partial,
}

/// Keep every exact match in input order. Widen only if none matched.
/// Punctuation-only titles are literal and never trigger a substring search.
pub fn find_titles<'a, T>(
    items: &'a [T],
    title: &str,
    name: impl Fn(&T) -> &str,
) -> (Vec<&'a T>, TitleMatch) {
    let all = Window {
        offset: 0,
        limit: usize::MAX,
    };
    let (hits, kind, _) = all.find_titles(items, title, |item| name(*item));
    (hits, kind)
}

/// Where a listing starts and how many rows it shows.
///
/// `limit` is `usize::MAX` when `--all` was given: "everything" is a very large
/// window rather than a special case every caller would have to remember.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Window {
    /// Rows skipped before the first one shown.
    pub offset: usize,
    /// Rows shown from there.
    pub limit: usize,
}

impl Window {
    /// Return the visible matches, match mode and total before pagination.
    /// Generated entries outside the window can be dropped immediately.
    pub fn find_titles<T>(
        &self,
        items: impl IntoIterator<Item = T>,
        title: &str,
        name: impl Fn(&T) -> &str,
    ) -> (Vec<T>, TitleMatch, usize) {
        let Some(search) = SearchText::new(title) else {
            return (Vec::new(), TitleMatch::Exact, 0);
        };
        let mut hits = Vec::new();
        let mut total = 0;
        let mut kind = match search {
            SearchText::Literal(_) => TitleMatch::Exact,
            SearchText::Folded(_) => TitleMatch::Partial,
        };
        for item in items {
            let key = search.name_key(name(&item));
            if key == search.needle() {
                if kind == TitleMatch::Partial {
                    hits.clear();
                    total = 0;
                    kind = TitleMatch::Exact;
                }
            } else if kind == TitleMatch::Exact || !key.contains(search.needle()) {
                continue;
            }
            if total >= self.offset && hits.len() < self.limit {
                hits.push(item);
            }
            total += 1;
        }
        (hits, kind, total)
    }

    /// Apply the window after matching, without renumbering the entries.
    pub fn select<T>(&self, items: impl IntoIterator<Item = T>) -> impl Iterator<Item = T> {
        items.into_iter().skip(self.offset).take(self.limit)
    }

    /// Row numbers shown, counting from one, given how many there are in all.
    ///
    /// `None` for an empty window or one past the end — which is not an error but
    /// does need saying, or an empty screen reads as an empty library.
    pub fn shown(&self, total: usize) -> Option<(usize, usize)> {
        if self.limit == 0 || self.offset >= total {
            return None;
        }
        let last = total.min(self.offset.saturating_add(self.limit));
        Some((self.offset + 1, last))
    }
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
