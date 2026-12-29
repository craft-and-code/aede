//! Catalogue query syntax shared by Aède and Zénodote.
//!
//! Applications resolve each condition while parsing. Unknown fields therefore
//! fail before evaluation, even on an empty catalogue.

use std::cmp::Ordering;

mod byte_bound;
mod parsing;
mod spelling;
mod text;

pub use byte_bound::ByteBound;
pub use parsing::parse;
pub use spelling::{Spelling, SpellingScore};
pub use text::{SearchText, fold_char, normalize};

/// The boolean structure of a query with application-specific leaves.
#[derive(Clone, Debug, PartialEq)]
pub enum Expression<T> {
    /// Empty input matches every record.
    All,
    /// Explicit or implicit conjunction.
    And(Vec<Self>),
    /// Alternatives, with lower precedence than conjunction.
    Or(Vec<Self>),
    /// Negated expression.
    Not(Box<Self>),
    /// One validated condition.
    Term(T),
}

impl<T> Expression<T> {
    /// Evaluate against a single record, short circuiting boolean operators.
    pub fn matches(&self, test: &impl Fn(&T) -> bool) -> bool {
        match self {
            Self::All => true,
            Self::And(parts) => parts.iter().all(|part| part.matches(test)),
            Self::Or(parts) => parts.iter().any(|part| part.matches(test)),
            Self::Not(part) => !part.matches(test),
            Self::Term(term) => test(term),
        }
    }
}

/// A single token with quoting preserved where it affects interpretation.
pub enum Condition<'a> {
    /// A fully quoted token or explicit free text with the wildcard field.
    Literal(&'a str),
    /// A bare word may name a flag in the application's vocabulary.
    Word(&'a str),
    /// A named condition, split at the first colon.
    Field {
        /// Field spelling as entered.
        name: &'a str,
        /// Value including any operator.
        value: &'a str,
        /// An initial equals sign inside quotes belongs to the text.
        quoted_equality: bool,
    },
}

/// Resolves catalogue-specific field names and validates their operands.
pub trait FromCondition: Sized {
    /// Compile one term into a form ready to evaluate.
    fn from_condition(condition: Condition<'_>) -> Result<Self, QueryError>;
}

/// How two numbers are compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compare {
    /// `=`
    Equal,
    /// `>`
    Greater,
    /// `>=`
    AtLeast,
    /// `<`
    Less,
    /// `<=`
    AtMost,
}

impl Compare {
    /// Whether a comparison of the actual value against the bound succeeds.
    pub fn accepts(self, order: Ordering) -> bool {
        match self {
            Self::Equal => order == Ordering::Equal,
            Self::Greater => order == Ordering::Greater,
            Self::AtLeast => order != Ordering::Less,
            Self::Less => order == Ordering::Less,
            Self::AtMost => order != Ordering::Greater,
        }
    }
}

/// Why a query could not be read.
#[derive(Debug, Clone, PartialEq)]
pub struct QueryError {
    /// What went wrong, worded for the person who typed it.
    pub message: String,
}

impl std::fmt::Display for QueryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for QueryError {}

/// Construct an error for an invalid field or operand.
pub fn error(message: impl Into<String>) -> QueryError {
    QueryError {
        message: message.into(),
    }
}

/// Parse containment or an unquoted exact comparison.
pub fn text_test<T>(
    value: &str,
    quoted_equality: bool,
    contains: impl FnOnce(String) -> T,
    exact: impl FnOnce(String) -> T,
) -> Result<T, QueryError> {
    if value.is_empty() {
        return Err(error("a field needs something after the colon"));
    }
    if !quoted_equality && let Some(raw) = value.strip_prefix('=') {
        if raw.is_empty() {
            return Err(error("an exact comparison needs a value"));
        }
        return Ok(exact(raw.to_owned()));
    }
    Ok(contains(value.to_owned()))
}

/// Read a flag value using the same aliases in every catalogue.
pub fn flag(value: &str) -> Result<bool, QueryError> {
    match value.to_lowercase().as_str() {
        "true" | "yes" | "1" => Ok(true),
        "false" | "no" | "0" => Ok(false),
        other => Err(error(format!(
            "\"{other}\" is not a yes or a no: try true or false"
        ))),
    }
}

/// Parse a comparison or an inclusive range with optional endpoints.
pub fn numeric_test<Bound: PartialOrd, Output>(
    value: &str,
    parse: impl Fn(&str) -> Result<Option<Bound>, QueryError>,
    compare: impl FnOnce(Compare, Bound) -> Output,
    between: impl FnOnce(Option<Bound>, Option<Bound>) -> Output,
) -> Result<Output, QueryError> {
    // Either end of a range may be left open: `1990..`, `..1999`.
    if let Some((low, high)) = value.split_once("..") {
        let low = parse(low)?;
        let high = parse(high)?;
        if low.is_none() && high.is_none() {
            return Err(error("a range needs at least one bound"));
        }
        if let (Some(low), Some(high)) = (&low, &high)
            && low > high
        {
            return Err(error("the lower range bound exceeds the upper bound"));
        }
        return Ok(between(low, high));
    }
    let (operator, raw) = [
        (">=", Compare::AtLeast),
        ("<=", Compare::AtMost),
        (">", Compare::Greater),
        ("<", Compare::Less),
        ("=", Compare::Equal),
    ]
    .into_iter()
    .find_map(|(prefix, operator)| value.strip_prefix(prefix).map(|raw| (operator, raw)))
    .unwrap_or((Compare::Equal, value));
    let number = parse(raw)?.ok_or_else(|| error(format!("\"{raw}\" is not a number")))?;
    Ok(compare(operator, number))
}

/// Read an optional nonnegative number, rejecting infinities and NaN.
pub fn number(raw: &str) -> Result<Option<f64>, QueryError> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    let value = raw
        .parse()
        .map_err(|_| error(format!("\"{raw}\" is not a number")))?;
    finite_number(value, raw).map(Some)
}

/// Validate a converted numeric bound.
pub fn finite_number(number: f64, raw: &str) -> Result<f64, QueryError> {
    if !number.is_finite() || number < 0.0 {
        return Err(error(format!("\"{raw}\" must be finite and nonnegative")));
    }
    Ok(number)
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
