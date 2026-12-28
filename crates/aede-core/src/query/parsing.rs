//! Parsing and strict validation of query expressions.

use super::*;

// --------------------------------------------------------------------------
// Reading a query
// --------------------------------------------------------------------------

/// Splits a query into its words, keeping quoted runs whole.
///
/// Parentheses are words of their own so that `(a OR b)` needs no spaces around
/// them, which nobody would remember to type.
fn tokenize(input: &str) -> Result<Vec<Word>, QueryError> {
    let mut out = Vec::new();
    let mut current = Word::default();
    let mut quote: Option<char> = None;
    let mut quoted = false;
    for ch in input.chars() {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => current.push(ch, true),
            None if ch == '"' || (ch == '\'' && current.opens_single_quote(quoted)) => {
                // Keep a unary prefix separate even when its quoted operand is empty.
                if !quoted && !current.text.is_empty() && current.text.chars().all(|ch| ch == '-') {
                    out.push(std::mem::take(&mut current));
                }
                current.literal |= current.text.is_empty();
                quote = Some(ch);
                quoted = true;
            }
            None if ch.is_whitespace() => {
                if !current.text.is_empty() || quoted {
                    out.push(std::mem::take(&mut current));
                    quoted = false;
                }
            }
            None if ch == '(' || ch == ')' => {
                if !current.text.is_empty() || quoted {
                    out.push(std::mem::take(&mut current));
                    quoted = false;
                }
                out.push(Word {
                    text: ch.to_string(),
                    ..Word::default()
                });
            }
            None => current.push(ch, false),
        }
    }
    if quote.is_some() {
        return Err(error("a quotation mark is left open"));
    }
    if !current.text.is_empty() || quoted {
        out.push(current);
    }
    Ok(out)
}

#[derive(Default)]
struct Word {
    text: String,
    field_end: Option<usize>,
    // A fully quoted token is free text, even when it resembles syntax.
    literal: bool,
    // Text comparisons distinguish title:"=Live" from title:="Live".
    quoted_equality: bool,
}

impl Word {
    fn opens_single_quote(&self, quoted: bool) -> bool {
        // An apostrophe within an unquoted value belongs to the text. Once a
        // quoted run starts, adjacent quoted runs can still join in one value.
        quoted
            || self.text.bytes().all(|byte| byte == b'-')
            || self
                .field_end
                .is_some_and(|end| matches!(&self.text[end..], "" | "=" | "<" | ">" | "<=" | ">="))
    }

    fn push(&mut self, ch: char, quoted: bool) {
        self.literal &= quoted;
        if ch == '=' && quoted && self.field_end == Some(self.text.len()) {
            self.quoted_equality = true;
        }
        self.text.push(ch);
        if ch == ':' && self.field_end.is_none() {
            self.field_end = Some(self.text.len());
        }
    }

    fn syntax(&self) -> &str {
        if self.literal { "" } else { &self.text }
    }
}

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
    let words = tokenize(input)?;
    if let Some(limit) = part_limit {
        let parts: usize = words
            .iter()
            .map(|word| {
                let syntax = word.syntax();
                let rest = syntax.trim_start_matches('-');
                let negations = syntax.len() - rest.len();
                negations + usize::from(negations == 0 || !rest.is_empty())
            })
            .sum();
        if parts > limit {
            return Err(error("query has too many terms, parentheses or negations"));
        }
    }
    parse_words(&words)
}

pub(super) fn parse_conditions(input: &str) -> Result<Query, QueryError> {
    parse_words(&tokenize(input)?)
}

fn parse_words(words: &[Word]) -> Result<Query, QueryError> {
    if words.is_empty() {
        return Ok(Query::All);
    }
    let mut at = 0usize;
    let query = parse_or(words, &mut at, 0)?;
    if at < words.len() {
        return Err(error(format!(
            "\"{}\" is one bracket too many",
            words[at].text
        )));
    }
    Ok(query)
}

fn parse_or(words: &[Word], at: &mut usize, depth: usize) -> Result<Query, QueryError> {
    let mut parts = vec![parse_and(words, at, depth)?];
    while *at < words.len() && is_or(words[*at].syntax()) {
        *at += 1;
        parts.push(parse_and(words, at, depth)?);
    }
    Ok(if parts.len() == 1 {
        parts.remove(0)
    } else {
        Query::Or(parts)
    })
}

fn is_or(word: &str) -> bool {
    word.eq_ignore_ascii_case("or") || word == "|" || word == "||"
}

fn parse_and(words: &[Word], at: &mut usize, depth: usize) -> Result<Query, QueryError> {
    let mut parts: Vec<Query> = Vec::new();
    while *at < words.len() && words[*at].syntax() != ")" && !is_or(words[*at].syntax()) {
        // `AND` may be written, and is what juxtaposition already means.
        if words[*at].syntax().eq_ignore_ascii_case("and") {
            if parts.is_empty() {
                return Err(error("AND needs an expression before it"));
            }
            *at += 1;
            if *at >= words.len()
                || words[*at].syntax() == ")"
                || is_or(words[*at].syntax())
                || words[*at].syntax().eq_ignore_ascii_case("and")
            {
                return Err(error("AND needs an expression after it"));
            }
            parts.push(parse_unary(words, at, depth)?);
            continue;
        }
        parts.push(parse_unary(words, at, depth)?);
    }
    if parts.is_empty() {
        return Err(error("something is missing between the brackets"));
    }
    Ok(if parts.len() == 1 {
        parts.remove(0)
    } else {
        Query::And(parts)
    })
}

fn parse_unary(words: &[Word], at: &mut usize, depth: usize) -> Result<Query, QueryError> {
    let Some(word) = words.get(*at) else {
        return Err(error("an expression is missing"));
    };
    parse_unary_word(words, at, depth, &word.text, word)
}

fn parse_unary_word(
    words: &[Word],
    at: &mut usize,
    depth: usize,
    word: &str,
    token: &Word,
) -> Result<Query, QueryError> {
    if depth > 128 {
        return Err(error("a query exceeds 128 nested brackets or negations"));
    }
    if word.is_empty() {
        *at += 1;
        return Ok(Query::All);
    }
    if token.literal {
        *at += 1;
        return Ok(Query::Term(Term {
            field: Field::Anything,
            test: Test::Contains(word.to_string()),
        }));
    }
    if word.eq_ignore_ascii_case("and") || is_or(word) {
        return Err(error(format!("{word} needs an expression on both sides")));
    }
    if word == "-" || word.eq_ignore_ascii_case("not") {
        *at += 1;
        if *at >= words.len() {
            return Err(error("nothing follows the minus sign"));
        }
        return Ok(Query::Not(Box::new(parse_unary(words, at, depth + 1)?)));
    }
    if let Some(rest) = word.strip_prefix('-')
        && !rest.is_empty()
    {
        // `-genre:metal`, the common spelling, with no space after the sign.
        // Borrow the token suffix. Cloning all remaining words for every
        // negative term makes a flat, shallow query quadratic in its length.
        let negated = parse_unary_word(words, at, depth + 1, rest, token)?;
        return Ok(Query::Not(Box::new(negated)));
    }
    if word == "(" {
        *at += 1;
        let inside = parse_or(words, at, depth + 1)?;
        if *at >= words.len() || words[*at].syntax() != ")" {
            return Err(error("a bracket is left open"));
        }
        *at += 1;
        return Ok(inside);
    }
    if word == ")" {
        return Err(error("a closing bracket has nothing to close"));
    }
    let term = parse_term(word, token.quoted_equality)?;
    *at += 1;
    Ok(Query::Term(term))
}

fn parse_term(word: &str, quoted_equality: bool) -> Result<Term, QueryError> {
    let Some((name, value)) = word.split_once(':') else {
        // A bare word is a question when it names a field that can be asked
        // one, and a search otherwise.
        if let Some(field) = field_named(word)
            && asks_whether_it_holds_anything(&field)
        {
            return Ok(Term {
                field,
                test: Test::Set,
            });
        }
        return Ok(Term {
            field: Field::Anything,
            test: Test::Contains(word.to_string()),
        });
    };
    if name == "*" {
        if value.is_empty() {
            return Err(error("a field needs something after the colon"));
        }
        return Ok(Term {
            field: Field::Anything,
            test: Test::Contains(value.to_string()),
        });
    }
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
        match value.to_lowercase().as_str() {
            "true" | "yes" | "1" => return Ok(Test::Set),
            "false" | "no" | "0" => return Ok(Test::Unset),
            other => {
                return Err(error(format!(
                    "\"{other}\" is not a yes or a no: try true or false"
                )));
            }
        }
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
    if !quoted_equality && let Some(exact) = value.strip_prefix('=') {
        if exact.is_empty() {
            return Err(error("an exact comparison needs a value"));
        }
        return Ok(Test::Is(exact.to_string()));
    }
    Ok(Test::Contains(value.to_string()))
}

fn numeric_test<Bound: PartialOrd>(
    value: &str,
    parse: impl Fn(&str) -> Result<Option<Bound>, QueryError>,
    compare: impl FnOnce(Compare, Bound) -> Test,
    between: impl FnOnce(Option<Bound>, Option<Bound>) -> Test,
) -> Result<Test, QueryError> {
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

    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    if *field == Field::Duration
        && let Some((minutes, seconds)) = raw.split_once(':')
    {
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
    let number: f64 = raw
        .parse()
        .map_err(|_| error(format!("\"{raw}\" is not a number")))?;
    // Durations are stored in milliseconds and typed in seconds.
    let number = if *field == Field::Duration {
        finite_number(number, raw)?;
        milliseconds(raw)?
    } else {
        number
    };
    finite_number(number, raw).map(Some)
}

fn finite_number(number: f64, raw: &str) -> Result<f64, QueryError> {
    if !number.is_finite() || number < 0.0 {
        return Err(error(format!("\"{raw}\" must be finite and nonnegative")));
    }
    Ok(number)
}
