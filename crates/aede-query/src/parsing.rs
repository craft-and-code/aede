use super::{Condition, Expression, FromCondition, QueryError, error};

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

/// Parse an expression with an optional budget counting terms, parentheses
/// and individual negations, including those attached to a word.
pub fn parse<T: FromCondition>(
    input: &str,
    part_limit: Option<usize>,
) -> Result<Expression<T>, QueryError> {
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

fn parse_words<T: FromCondition>(words: &[Word]) -> Result<Expression<T>, QueryError> {
    if words.is_empty() {
        return Ok(Expression::All);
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

fn parse_or<T: FromCondition>(
    words: &[Word],
    at: &mut usize,
    depth: usize,
) -> Result<Expression<T>, QueryError> {
    let mut parts = vec![parse_and(words, at, depth)?];
    while *at < words.len() && is_or(words[*at].syntax()) {
        *at += 1;
        parts.push(parse_and(words, at, depth)?);
    }
    Ok(if parts.len() == 1 {
        parts.remove(0)
    } else {
        Expression::Or(parts)
    })
}

fn is_or(word: &str) -> bool {
    word.eq_ignore_ascii_case("or") || word == "|" || word == "||"
}

fn parse_and<T: FromCondition>(
    words: &[Word],
    at: &mut usize,
    depth: usize,
) -> Result<Expression<T>, QueryError> {
    let mut parts: Vec<Expression<T>> = Vec::new();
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
        Expression::And(parts)
    })
}

fn parse_unary<T: FromCondition>(
    words: &[Word],
    at: &mut usize,
    depth: usize,
) -> Result<Expression<T>, QueryError> {
    let Some(word) = words.get(*at) else {
        return Err(error("an expression is missing"));
    };
    parse_unary_word(words, at, depth, &word.text, word)
}

fn parse_unary_word<T: FromCondition>(
    words: &[Word],
    at: &mut usize,
    depth: usize,
    word: &str,
    token: &Word,
) -> Result<Expression<T>, QueryError> {
    if depth > 128 {
        return Err(error("a query exceeds 128 nested brackets or negations"));
    }
    if word.is_empty() {
        *at += 1;
        return Ok(Expression::All);
    }
    if token.literal {
        *at += 1;
        return T::from_condition(Condition::Literal(word)).map(Expression::Term);
    }
    if word.eq_ignore_ascii_case("and") || is_or(word) {
        return Err(error(format!("{word} needs an expression on both sides")));
    }
    if word == "-" || word.eq_ignore_ascii_case("not") {
        *at += 1;
        if *at >= words.len() {
            return Err(error("nothing follows the minus sign"));
        }
        return Ok(Expression::Not(Box::new(parse_unary(
            words,
            at,
            depth + 1,
        )?)));
    }
    if let Some(rest) = word.strip_prefix('-')
        && !rest.is_empty()
    {
        // `-genre:metal`, the common spelling, with no space after the sign.
        // Borrow the token suffix. Cloning all remaining words for every
        // negative term makes a flat, shallow query quadratic in its length.
        let negated = parse_unary_word(words, at, depth + 1, rest, token)?;
        return Ok(Expression::Not(Box::new(negated)));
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
    let condition = match word.split_once(':') {
        Some(("*", "")) => return Err(error("a field needs something after the colon")),
        Some(("*", value)) => Condition::Literal(value),
        Some((name, value)) => Condition::Field {
            name,
            value,
            quoted_equality: token.quoted_equality,
        },
        None => Condition::Word(word),
    };
    *at += 1;
    T::from_condition(condition).map(Expression::Term)
}
