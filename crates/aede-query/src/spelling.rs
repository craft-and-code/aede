//! Opt-in spelling suggestions for submitted searches. Inspired by Dominik
//! Powirski (@Szpieg0) in <https://github.com/craft-and-code/aede/pull/5>.
use crate::normalize;

const MAX_CHARS: usize = 64;

/// A prepared free-text spelling, independent of exact search and query predicates.
pub struct Spelling {
    words: Vec<Word>,
}

struct Word {
    text: String,
    letters: Vec<char>,
    budget: u8,
}

/// Fewer edits rank first, with shorter matching names breaking ties.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct SpellingScore {
    edits: u8,
    extra_words: usize,
}

impl Spelling {
    /// Prepare up to 64 normalized characters. Short words and numbers stay
    /// literal, and at least one word must allow an edit.
    pub fn new(input: &str) -> Option<Self> {
        let key = normalize(input);
        if key.chars().count() > MAX_CHARS {
            return None;
        }
        let words: Vec<_> = key
            .split_whitespace()
            .map(|text| {
                let letters: Vec<_> = text.chars().collect();
                let budget = if letters.iter().all(|c| c.is_alphabetic()) {
                    match letters.len() {
                        0..=4 => 0,
                        5..=7 => 1,
                        _ => 2,
                    }
                } else {
                    0
                };
                Word {
                    text: text.to_owned(),
                    letters,
                    budget,
                }
            })
            .collect();
        words.iter().any(|w| w.budget > 0).then_some(Self { words })
    }

    /// Match consecutive whole words within a name. All words together may
    /// use at most two edits, including adjacent letter transpositions.
    pub fn score(&self, name: &str) -> Option<SpellingScore> {
        let key = normalize(name);
        let mut start = key.split_whitespace();
        let extra_words = start.clone().count().checked_sub(self.words.len())?;
        (0..=extra_words)
            .filter_map(|_| {
                let mut window = start.clone();
                start.next();
                let edits = self.words.iter().try_fold(0, |used, word| {
                    Some(used + word.distance(window.next()?, 2 - used)?)
                })?;
                Some(SpellingScore { edits, extra_words })
            })
            .min()
    }
}

impl Word {
    fn distance(&self, candidate: &str, remaining: u8) -> Option<u8> {
        if self.text == candidate {
            return Some(0);
        }
        let limit = self.budget.min(remaining);
        let width = usize::from(limit);
        let n = self.letters.len();
        let len = candidate.chars().count();
        if limit == 0
            || len < 5
            || n.abs_diff(len) > width
            || !candidate.chars().all(char::is_alphabetic)
        {
            return None;
        }

        // Optimal string alignment (restricted Damerau-Levenshtein). Only
        // cells within the edit budget of the diagonal can reach the end.
        let outside = limit + 1;
        let mut older = [outside; MAX_CHARS + 1];
        let mut previous = older;
        let mut row = older;
        for (i, cell) in previous.iter_mut().take(width + 1).enumerate() {
            *cell = i as u8;
        }
        let mut last = None;
        for (index, c) in candidate.chars().enumerate() {
            let i = index + 1;
            let first = i.saturating_sub(width).max(1);
            let end = n.min(i + width);
            row[first - 1] = if i <= width { i as u8 } else { outside };
            let mut best = outside;
            for j in first..=end {
                let expected = self.letters[j - 1];
                let mut cost = (previous[j] + 1)
                    .min(row[j - 1] + 1)
                    .min(previous[j - 1] + u8::from(c != expected));
                if j >= 2 && last == Some(expected) && self.letters[j - 2] == c {
                    cost = cost.min(older[j - 2] + 1);
                }
                row[j] = cost;
                best = best.min(cost);
            }
            if best > limit {
                return None;
            }
            std::mem::swap(&mut older, &mut previous);
            std::mem::swap(&mut previous, &mut row);
            last = Some(c);
        }
        (previous[n] <= limit).then_some(previous[n])
    }
}

#[cfg(test)]
#[path = "spelling_tests.rs"]
mod tests;
