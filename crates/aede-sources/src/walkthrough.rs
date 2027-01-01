//! A review session walks a fixed, already filtered selection. The application
//! owns the cards and saves each decision before confirming it to the session.
use super::ReviewDecision;
use std::io::{self, BufRead, Read};

const MAX_REPLY_BYTES: usize = 4096;

/// Render one field on a terminal without changing the order of the adjacent
/// labels. Ordinary text in right-to-left scripts remains readable.
pub fn literal(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_control()
            || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}'
            | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
    }
    out
}

/// A prompt either navigated, requests a durable change, or needs a response.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    /// Save this decision, or undo the current one for None.
    Save(Option<ReviewDecision>),
    Moved,
    First,
    Undecided,
    Help,
    Quit,
    Invalid,
}

/// Count saved actions, including multiple edits of the same card.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub accepted: usize,
    pub rejected: usize,
    pub undone: usize,
    pub withdrawn: usize,
}

#[derive(Default)]
pub struct Session {
    index: usize,
    summary: Summary,
}

impl Session {
    pub fn index(&self) -> usize {
        self.index
    }

    pub fn summary(&self) -> &Summary {
        &self.summary
    }

    /// Read one complete answer, including an optional line ending. Stop on
    /// overflow so neither a truncated prefix nor its suffix can be applied.
    /// The caller must end the session on a read error.
    pub fn read_action(
        &mut self,
        input: &mut impl BufRead,
        prior: Option<ReviewDecision>,
    ) -> io::Result<Action> {
        let mut line = String::new();
        let size = input
            .take(MAX_REPLY_BYTES as u64 + 1)
            .read_line(&mut line)?;
        if size == 0 {
            return Ok(Action::Quit);
        }
        if size > MAX_REPLY_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Review answer too long (maximum 4096 bytes including the line ending)",
            ));
        }
        Ok(self.answer(&line, prior))
    }

    /// Call only for a line of input. An empty line skips, EOF ends the session.
    pub fn answer(&mut self, line: &str, prior: Option<ReviewDecision>) -> Action {
        if line.len() > MAX_REPLY_BYTES {
            return Action::Invalid;
        }
        match line.trim().to_ascii_lowercase().as_str() {
            "a" | "accept" => Action::Save(Some(ReviewDecision::Accepted)),
            "r" | "reject" => Action::Save(Some(ReviewDecision::Rejected)),
            "u" | "undo" if prior.is_some() => Action::Save(None),
            "u" | "undo" => Action::Undecided,
            "s" | "skip" | "n" | "next" | "" => {
                self.index += 1;
                Action::Moved
            }
            "p" | "previous" if self.index == 0 => Action::First,
            "p" | "previous" => {
                self.index -= 1;
                Action::Moved
            }
            "?" | "h" | "help" => Action::Help,
            "q" | "quit" => Action::Quit,
            _ => Action::Invalid,
        }
    }

    /// The caller replaced the current card with the saved version.
    pub fn saved(&mut self, decision: Option<ReviewDecision>) {
        match decision {
            Some(ReviewDecision::Accepted) => self.summary.accepted += 1,
            Some(ReviewDecision::Rejected) => self.summary.rejected += 1,
            None => self.summary.undone += 1,
        }
        self.index += 1;
    }

    /// Undo removed this card. Its successor already occupies the same index.
    pub fn withdrawn(&mut self) {
        self.summary.withdrawn += 1;
    }
}

#[cfg(test)]
#[path = "walkthrough_tests.rs"]
mod tests;
