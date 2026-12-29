use super::*;

#[derive(Debug, PartialEq)]
enum Term {
    Text(String),
    Is(String),
    Flag,
}

impl FromCondition for Term {
    fn from_condition(condition: Condition<'_>) -> Result<Self, QueryError> {
        match condition {
            Condition::Field {
                name: "title",
                value,
                quoted_equality,
            } => text_test(value, quoted_equality, Self::Text, Self::Is),
            Condition::Field { name, .. } => Err(error(format!("unknown {name}"))),
            Condition::Word("flag") => Ok(Self::Flag),
            Condition::Literal(word) | Condition::Word(word) => Ok(Self::Text(word.into())),
        }
    }
}

fn read(s: &str) -> Expression<Term> {
    parse(s, None).unwrap()
}

#[test]
fn conjunction_binds_before_alternatives_and_can_be_implicit() {
    assert_eq!(read("a OR b -c"), read("a || (b AND NOT c)"));
    let query = read("(a | b) -flag");
    assert!(query.matches(&|t| *t == Term::Text("b".into())));
    assert!(!query.matches(&|_| true));
    assert!(read("").matches(&|_| false));
}

#[test]
fn quoted_syntax_is_text_and_apostrophes_survive() {
    assert_eq!(read(r#""flag""#), read("*:flag"));
    assert_ne!(read("flag"), read("*:flag"));
    assert_eq!(
        read(r#""title:x""#),
        Expression::Term(Term::Text("title:x".into()))
    );
    assert_eq!(
        read(r#"title:="L'aube""#),
        Expression::Term(Term::Is("L'aube".into()))
    );
    assert_eq!(
        read(r#"title:"=L'aube""#),
        Expression::Term(Term::Text("=L'aube".into()))
    );
}

#[test]
fn rejects_partial_expressions_and_invalid_domains() {
    for s in [
        "a AND",
        "()",
        "x OR )",
        "title:=",
        "a 'b",
        "title:",
        "*:",
        "x OR bad:y",
    ] {
        assert!(parse::<Term>(s, None).is_err(), "{s}");
    }
}

#[test]
fn limits_charge_attached_negations_and_exclude_quoted_syntax() {
    assert!(parse::<Term>("(--x)", Some(5)).is_ok());
    assert!(parse::<Term>("(--x)", Some(4)).is_err());
    assert!(parse::<Term>(r#""(--x)""#, Some(1)).is_ok());
    assert!(parse::<Term>(&format!("{}x", "-".repeat(129)), None).is_err());
}

#[test]
fn rejects_non_finite_reversed_and_empty_ranges() {
    let check = |s: &str| numeric_test(s, number, |_, _| false, |_, _| true);
    for s in ["NaN", "1e999", "<-1", "..", "5..2", "=>1"] {
        assert!(check(s).is_err(), "{s}");
    }
    assert!(check("..2").unwrap());
    assert!(!check(">=2").unwrap());
}

#[test]
fn size_bounds_preserve_precision_beyond_f64() {
    let bound = ByteBound::parse("9007199254740993.5").unwrap().unwrap();
    assert_eq!(bound.compare_to_bytes(9007199254740993), Ordering::Less);
    assert_eq!(bound.compare_to_bytes(9007199254740994), Ordering::Greater);
}

#[test]
fn text_matching_folds_accents_and_retains_symbol_only_terms() {
    assert!(SearchText::new("oeuvre").unwrap().matches_exactly("Œuvre"));
    let symbols = SearchText::new("!!!").unwrap();
    assert!(symbols.occurs_in("Hey!!!"));
    assert!(!symbols.occurs_in("Hey"));
}
