//! Term projection retains the canonical parser's field and comparison semantics.
use super::*;
pub(super) fn fields() -> Vec<Value> {
    let mut seen = Vec::new();
    let mut out = vec![json!({"name":"*","operators":["contains"]})];
    for (name, field) in FIELD_NAMES {
        if seen.contains(field) {
            continue;
        }
        seen.push(field.clone());
        let mut operators = if *field == Field::Member {
            vec!["is"]
        } else if is_numeric(field) {
            vec!["eq", "gt", "gte", "lt", "lte", "between"]
        } else if is_flag(field) {
            vec!["set", "unset"]
        } else {
            vec!["contains", "is"]
        };
        if asks_whether_it_holds_anything(field) && !operators.contains(&"set") {
            operators.push("set");
        }
        if supports_mbid(field) {
            operators.push("mbid");
        }
        out.push(json!({"name":name,"operators":operators}));
    }
    out
}
fn name(field: &Field) -> Result<&'static str, String> {
    if *field == Field::Anything {
        return Ok("*");
    }
    FIELD_NAMES
        .iter()
        .find(|(_, f)| f == field)
        .map(|(n, _)| *n)
        .ok_or_else(|| "Unsupported visual field.".into())
}

fn comparison_name(compare: Compare) -> &'static str {
    match compare {
        Compare::Equal => "eq",
        Compare::Greater => "gt",
        Compare::AtLeast => "gte",
        Compare::Less => "lt",
        Compare::AtMost => "lte",
    }
}

pub(super) fn project(term: &Term) -> Result<Value, String> {
    let display = |n: f64| {
        let number = n.to_string();
        if term.field == Field::Duration {
            // Shift the displayed decimal point rather than rounding again
            // through float division; compile must recover the same ms bound.
            let (sign, number) = number
                .strip_prefix('-')
                .map_or(("", number.as_str()), |number| ("-", number));
            let (whole, fraction) = number.split_once('.').unwrap_or((number, ""));
            let whole = format!("{whole:0>4}");
            let point = whole.len() - 3;
            format!("{sign}{}.{}{}", &whole[..point], &whole[point..], fraction)
                .trim_end_matches('0')
                .trim_end_matches('.')
                .to_owned()
        } else {
            number
        }
    };
    let mut result = json!({"kind":"term","field":name(&term.field)?});
    let (operator, value) = match &term.test {
        Test::Contains(text) => ("contains", json!(text)),
        Test::Is(text) => ("is", json!(text)),
        Test::MusicBrainz(id) => ("mbid", json!(id)),
        Test::Compare(compare, number) => (comparison_name(*compare), json!(display(*number))),
        Test::Between(low, high) => {
            result["low"] = json!(low.map(display).unwrap_or_default());
            result["high"] = json!(high.map(display).unwrap_or_default());
            ("between", Value::Null)
        }
        Test::CompareBytes(compare, bound) => (comparison_name(*compare), json!(bound.as_str())),
        Test::BetweenBytes(low, high) => {
            result["low"] = json!(low.as_ref().map(ByteBound::as_str).unwrap_or_default());
            result["high"] = json!(high.as_ref().map(ByteBound::as_str).unwrap_or_default());
            ("between", Value::Null)
        }
        Test::Set => ("set", Value::Null),
        Test::Unset => ("unset", Value::Null),
    };
    result["operator"] = json!(operator);
    if !value.is_null() {
        result["value"] = value;
    }
    Ok(result)
}

fn quoted(text: &str) -> String {
    // Use the less frequent delimiter so valid existing titles do not expand past the rule budget.
    let (quote, other) = if text.matches('"').count() > text.matches('\'').count() {
        ('\'', '"')
    } else {
        ('"', '\'')
    };
    text.split(quote)
        .map(|part| format!("{quote}{part}{quote}"))
        .collect::<Vec<_>>()
        .join(&format!("{other}{quote}{other}"))
}

pub(super) fn emit(value: &Value) -> Result<String, String> {
    let field_name = value["field"].as_str().ok_or("Missing visual field.")?;
    let field = if field_name == "*" {
        Field::Anything
    } else {
        field_named(field_name).ok_or("Unknown visual field.")?
    };
    let operator = value["operator"].as_str().ok_or("Missing comparison.")?;
    let (allowed, suffix) = match operator {
        "contains" | "is" | "mbid" => {
            let text = value["value"].as_str().ok_or("Missing condition text.")?;
            (
                vec!["kind", "field", "operator", "value"],
                format!(
                    "{}{}",
                    if operator == "contains" { "" } else { "=" },
                    quoted(text)
                ),
            )
        }
        "eq" | "gt" | "gte" | "lt" | "lte" => {
            let number = value["value"].as_str().ok_or("Missing numeric value.")?;
            (
                vec!["kind", "field", "operator", "value"],
                format!(
                    "{}{number}",
                    match operator {
                        "eq" => "=",
                        "gt" => ">",
                        "gte" => ">=",
                        "lt" => "<",
                        _ => "<=",
                    }
                ),
            )
        }
        "between" => {
            let low = value["low"].as_str().ok_or("Missing lower bound.")?;
            let high = value["high"].as_str().ok_or("Missing upper bound.")?;
            (
                vec!["kind", "field", "operator", "low", "high"],
                format!("{low}..{high}"),
            )
        }
        "set" | "unset" => (
            vec!["kind", "field", "operator"],
            if operator == "set" { "true" } else { "false" }.into(),
        ),
        _ => return Err("Invalid comparison.".into()),
    };
    super::keys(value, &allowed)?;
    let expression = if field == Field::Anything {
        if operator != "contains" {
            return Err("Free text requires the contains comparison.".into());
        }
        format!("*:{suffix}")
    } else if operator == "set" && !is_flag(&field) {
        field_name.to_owned()
    } else if operator == "mbid" {
        format!("{field_name}.mbid:{suffix}")
    } else {
        format!("{field_name}:{suffix}")
    };
    let parsed = parse(&expression).map_err(|e| e.to_string())?;
    let Query::Term(actual) = parsed else {
        return Err("The condition cannot be represented without changing its meaning.".into());
    };
    if actual.field != field
        || project(&actual)?["operator"] != operator
        || matches!(&actual.test, Test::Contains(t) | Test::Is(t) | Test::MusicBrainz(t) if Some(t.as_str()) != value["value"].as_str())
    {
        return Err("The condition cannot be represented without changing its meaning.".into());
    }
    Ok(expression)
}
