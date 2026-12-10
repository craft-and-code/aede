//! Lossless visual rule documents over the same catalogue-query parser.
use super::*;
use serde_json::{Value, json};
#[path = "editor_terms.rs"]
mod terms;
const MAX_DOCUMENT: usize = 64 * 1024;
/// Project an intelligent rule, preserving boolean grouping, scopes and browsing filters.
pub fn inspect(expression: &str) -> Result<Value, String> {
    crate::collections::validate_smart_rule(expression)?;
    let parsed = parse(expression).map_err(|e| e.to_string())?;
    let root = match &parsed {
        Query::Browse(browse) => {
            let payload = expression
                .strip_prefix("browse-v1:")
                .ok_or("Invalid browse rule.")?;
            let mut filters = serde_json::from_str::<serde_json::Map<String, Value>>(payload)
                .map_err(|e| e.to_string())?;
            filters.remove("criteria");
            let criteria = browse.criteria.as_ref().map(node).transpose()?;
            json!({"kind":"browse","filters":filters,"criteria":criteria})
        }
        _ => node(&parsed)?,
    };
    let document = json!({"version":1,"root":root});
    validate_budget(&document)?;
    Ok(reply(expression, document))
}
/// Validate and compile a visual document; unknown fields and unrepresentable edits are refused.
pub fn compile(document: &Value) -> Result<Value, String> {
    validate_budget(document)?;
    keys(document, &["version", "root"])?;
    if document["version"] != 1 {
        return Err("Unsupported visual rule version.".into());
    }
    let mut remaining = 256usize;
    let expression = emit(&document["root"], 0, &mut remaining)?;
    crate::collections::validate_smart_rule(&expression)?;
    inspect(&expression)
}

/// Render an ordinary parsed query as syntax that round-trips to the same terms and groups.
pub fn condition_expression(query: &Query) -> Result<String, String> {
    let mut remaining = 256;
    let expression = emit(&node(query)?, 0, &mut remaining)?;
    if parse(&expression).is_ok_and(|parsed| &parsed == query) {
        Ok(expression)
    } else {
        Err("The expression cannot be represented without changing its meaning.".into())
    }
}
fn reply(expression: &str, document: Value) -> Value {
    json!({"expression":expression,"document":document,"fields":terms::fields(),"browse_views":["search","artists","tracks","albums","boxsets","compilations","countries","genres","composers","rated","favourites","tags","label"]})
}
fn validate_budget(document: &Value) -> Result<(), String> {
    let mut nodes = 4096;
    let mut bytes = MAX_DOCUMENT;
    preflight(document, 0, &mut nodes, &mut bytes)?;
    if serde_json::to_vec(document)
        .map_err(|e| e.to_string())?
        .len()
        > MAX_DOCUMENT
    {
        return Err("Visual rule exceeds 64 KiB.".into());
    }
    let mut remaining = 256usize;
    check_depth(&document["root"], 0, &mut remaining)
}
fn check_depth(value: &Value, depth: usize, remaining: &mut usize) -> Result<(), String> {
    if depth > 32 || *remaining == 0 {
        return Err("Visual rule exceeds 32 levels or 256 nodes.".into());
    }
    *remaining -= 1;
    if let Some(children) = value["children"].as_array() {
        for child in children {
            check_depth(child, depth + 1, remaining)?;
        }
    }
    if !value["child"].is_null() {
        check_depth(&value["child"], depth + 1, remaining)?;
    }
    if !value["criteria"].is_null() {
        check_depth(&value["criteria"], depth + 1, remaining)?;
    }
    Ok(())
}
fn keys(value: &Value, allowed: &[&str]) -> Result<(), String> {
    let object = value.as_object().ok_or("Invalid visual rule object.")?;
    if object.keys().any(|k| !allowed.contains(&k.as_str())) {
        return Err("Unknown visual rule field.".into());
    }
    Ok(())
}
fn node(query: &Query) -> Result<Value, String> {
    Ok(match query {
        Query::All => json!({"kind":"all"}),
        Query::And(children) | Query::Or(children) => {
            json!({"kind":if matches!(query,Query::And(_)){"and"}else{"or"},"children":children.iter().map(node).collect::<Result<Vec<_>,_>>()?})
        }
        Query::Not(child) => json!({"kind":"not","child":node(child)?}),
        Query::Term(term) => terms::project(term)?,
        Query::Manual(_) | Query::Browse(_) => {
            return Err("This rule cannot be nested in a visual condition.".into());
        }
    })
}
fn emit(value: &Value, depth: usize, remaining: &mut usize) -> Result<String, String> {
    if depth > 32 || *remaining == 0 {
        return Err("Visual rule exceeds its complexity budget.".into());
    }
    *remaining -= 1;
    match value["kind"].as_str() {
        Some("all") => {
            keys(value, &["kind"])?;
            Ok("\"\"".into())
        }
        Some("and" | "or") => {
            keys(value, &["kind", "children"])?;
            let children = value["children"]
                .as_array()
                .filter(|v| !v.is_empty())
                .ok_or("A condition group needs at least one condition.")?;
            let mut parts = Vec::new();
            for child in children {
                parts.push(format!("({})", emit(child, depth + 1, remaining)?));
            }
            Ok(parts.join(if value["kind"] == "and" {
                " AND "
            } else {
                " OR "
            }))
        }
        Some("not") => {
            keys(value, &["kind", "child"])?;
            Ok(format!(
                "NOT ({})",
                emit(&value["child"], depth + 1, remaining)?
            ))
        }
        Some("term") => terms::emit(value),
        Some("browse") if depth == 0 => {
            keys(value, &["kind", "filters", "criteria"])?;
            let mut filters = value["filters"]
                .as_object()
                .ok_or("Invalid browse filters.")?
                .clone();
            if filters.contains_key("criteria") {
                return Err("Browse criteria must use the visual condition.".into());
            }
            if !value["criteria"].is_null() {
                filters.insert(
                    "criteria".into(),
                    Value::String(emit(&value["criteria"], depth + 1, remaining)?),
                );
            }
            let text = serde_json::to_string(&filters).map_err(|e| e.to_string())?;
            Ok(format!("browse-v1:{text}"))
        }
        _ => Err("Invalid visual condition.".into()),
    }
}
#[cfg(test)]
#[path = "editor_tests.rs"]
mod tests;

fn preflight(
    value: &Value,
    depth: usize,
    nodes: &mut usize,
    bytes: &mut usize,
) -> Result<(), String> {
    if depth > 96 || *nodes == 0 {
        return Err("Visual rule exceeds its JSON budget.".into());
    }
    *nodes -= 1;
    let size = match value {
        Value::String(s) => s.len(),
        Value::Object(map) => map.keys().map(String::len).sum(),
        _ => 1,
    };
    *bytes = bytes
        .checked_sub(size)
        .ok_or("Visual rule exceeds its byte budget.")?;
    match value {
        Value::Array(a) => {
            for item in a {
                preflight(item, depth + 1, nodes, bytes)?;
            }
        }
        Value::Object(m) => {
            for item in m.values() {
                preflight(item, depth + 1, nodes, bytes)?;
            }
        }
        _ => {}
    }
    Ok(())
}
