//! Aède-specific query documents, fields and operands.

use super::*;
use aede_query::{Condition, Expression, FromCondition, finite_number, numeric_test};

/// Reads a query, rejecting incomplete operators and invalid numeric bounds.
///
/// Juxtaposition means AND. Durations accept seconds or `minutes:seconds`;
/// all numeric bounds must be finite and nonnegative.
///
/// ```
/// use aede_core::query::parse;
/// assert!(parse("(artist:ozzy OR artist:dio) duration:..5:00").is_ok());
/// assert!(parse("rating:NaN").is_err());
/// assert!(parse("title:Track AND").is_err());
/// ```
pub fn parse(input: &str) -> Result<Query, QueryError> {
    parse_input(input, None)
}

/// Parse a query with an additional token and unary-prefix budget for ordinary conditions.
/// Manual and browse documents retain their own grammar and bounds.
pub fn parse_with_part_limit(input: &str, limit: usize) -> Result<Query, QueryError> {
    parse_input(input, Some(limit))
}

fn parse_input(input: &str, part_limit: Option<usize>) -> Result<Query, QueryError> {
    if input.starts_with(crate::collections::PREFIX) {
        return crate::collections::ManualCollection::decode(input)
            .map(|m| Query::Manual(m.tracks))
            .map_err(|message| QueryError { message });
    }
    if let Some(value) = input.strip_prefix("browse-v1:") {
        return browse::parse(value).map(|filter| Query::Browse(Box::new(filter)));
    }
    aede_query::parse(input, part_limit).map(from_expression)
}

pub(super) fn parse_conditions(input: &str) -> Result<Query, QueryError> {
    aede_query::parse(input, None).map(from_expression)
}

// Keep the existing public Query variants alongside manual and browse documents.
fn from_expression(expression: Expression<Term>) -> Query {
    match expression {
        Expression::All => Query::All,
        Expression::Term(term) => Query::Term(term),
        Expression::And(parts) => Query::And(parts.into_iter().map(from_expression).collect()),
        Expression::Or(parts) => Query::Or(parts.into_iter().map(from_expression).collect()),
        Expression::Not(part) => Query::Not(Box::new(from_expression(*part))),
    }
}

impl FromCondition for Term {
    fn from_condition(condition: Condition<'_>) -> Result<Self, QueryError> {
        if let Condition::Word(word) = condition
            && let Some(field) = field_named(word)
            && asks_whether_it_holds_anything(&field)
        {
            return Ok(Self {
                field,
                test: Test::Set,
            });
        }
        match condition {
            Condition::Word(word) | Condition::Literal(word) => Ok(Self {
                field: Field::Anything,
                test: Test::Contains(word.to_owned()),
            }),
            Condition::Field {
                name,
                value,
                quoted_equality,
            } => parse_field(name, value, quoted_equality),
        }
    }
}

fn parse_field(name: &str, value: &str, quoted_equality: bool) -> Result<Term, QueryError> {
    let name = name.to_ascii_lowercase();
    let mbid_field = name.strip_suffix(".mbid");
    let Some(field) = field_named(mbid_field.unwrap_or(&name)) else {
        return Err(error(format!(
            "\"{name}\" is not a field.\nFields: {}",
            FIELD_NAMES
                .iter()
                .map(|(n, _)| *n)
                .collect::<Vec<_>>()
                .join(", ")
        )));
    };
    let test = if mbid_field.is_some() {
        if !supports_mbid(&field) {
            return Err(error("this field has no MusicBrainz identifier"));
        }
        let exact = value
            .strip_prefix('=')
            .filter(|exact| !quoted_equality && !exact.trim().is_empty())
            .ok_or_else(|| error("a MusicBrainz identifier requires an exact comparison (:=)"))?;
        Test::MusicBrainz(exact.to_owned())
    } else {
        parse_test(&field, value, quoted_equality)?
    };
    Ok(Term { field, test })
}

fn parse_test(field: &Field, value: &str, quoted_equality: bool) -> Result<Test, QueryError> {
    if *field == Field::Member {
        let exact = value
            .strip_prefix('=')
            .filter(|_| !quoted_equality)
            .ok_or_else(|| error("member requires an exact catalogue reference"))?;
        if !EntityRef::parse_token(exact).is_some_and(|reference| {
            !reference.key.trim().is_empty()
                && matches!(
                    reference.kind,
                    EntityKind::Track | EntityKind::Release | EntityKind::Artist
                )
        }) {
            return Err(error(
                "member requires a track, release or artist reference",
            ));
        }
        return Ok(Test::Is(exact.to_owned()));
    }
    if value.is_empty() {
        return Err(error("a field needs something after the colon"));
    }
    // A flag asked with a word: `lossless:false` reads better than `-lossless`
    // and means the same, so both are accepted rather than one being a trap.
    if is_flag(field) {
        return Ok(if aede_query::flag(value)? {
            Test::Set
        } else {
            Test::Unset
        });
    }
    if *field == Field::Size {
        return numeric_test(
            value,
            ByteBound::parse,
            Test::CompareBytes,
            Test::BetweenBytes,
        );
    }
    if is_numeric(field) {
        return numeric_test(
            value,
            |raw| parse_number(field, raw),
            Test::Compare,
            Test::Between,
        );
    }
    aede_query::text_test(value, quoted_equality, Test::Contains, Test::Is)
}

/// Reads a number, accepting `3:45` wherever a duration is expected.
fn parse_number(field: &Field, raw: &str) -> Result<Option<f64>, QueryError> {
    // Shift the decimal unit before rounding the comparison bound. Multiplying an
    // already rounded seconds value can move an exact millisecond boundary.
    fn milliseconds(raw: &str) -> Result<f64, QueryError> {
        let (coefficient, exponent) = raw.split_once(['e', 'E']).unwrap_or((raw, "0"));
        // Syntax is already checked by the seconds parser. Exponents outside
        // i64 can only overflow/underflow even after changing this unit.
        let exponent = exponent.parse::<i64>().unwrap_or_else(|_| {
            if exponent.starts_with('-') {
                i64::MIN
            } else {
                i64::MAX
            }
        });
        format!("{coefficient}e{}", exponent.saturating_add(3))
            .parse()
            .map_err(|_| error(format!("\"{raw}\" is not a number")))
    }

    if *field != Field::Duration {
        return aede_query::number(raw);
    }
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    if let Some((minutes, seconds)) = raw.split_once(':') {
        let minutes: f64 = minutes
            .parse()
            .map_err(|_| error(format!("\"{raw}\" is not a length")))?;
        let second_value: f64 = seconds
            .parse()
            .map_err(|_| error(format!("\"{raw}\" is not a length")))?;
        if !minutes.is_finite()
            || minutes < 0.0
            || minutes.fract() != 0.0
            || !second_value.is_finite()
            || !(0.0..60.0).contains(&second_value)
        {
            return Err(error(format!(
                "\"{raw}\" needs whole minutes and seconds below 60"
            )));
        }
        return finite_number(minutes * 60_000.0 + milliseconds(seconds)?, raw).map(Some);
    }
    aede_query::number(raw)?;
    finite_number(milliseconds(raw)?, raw).map(Some)
}
