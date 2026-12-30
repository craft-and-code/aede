use super::*;
use std::fs;

#[test]
fn literal_tables_quote_delimiters_double_quotes_and_line_endings() {
    let rows = vec![vec!["A; B".into(), "a\"b\r\nc".into(), "".into()]];
    assert_eq!(
        csv(&["A", "B", "C"], &rows, ';'),
        "A;B;C\r\n\"A; B\";\"a\"\"b\r\nc\";\r\n"
    );
    assert_eq!(escape("a,b", '\t'), "a,b");
}
#[test]
fn separators_are_one_scalar_and_cannot_break_the_record_syntax() {
    assert_eq!(separator(None).unwrap(), ',');
    assert_eq!(separator(Some("tab")).unwrap(), '\t');
    assert_eq!(separator(Some("§")).unwrap(), '§');
    for invalid in ["", "two", "\"", "\n", "\r"] {
        assert!(separator(Some(invalid)).is_err());
    }
}
#[test]
fn overlapping_inputs_keep_the_first_order_and_require_explicit_entries() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir =
        std::env::temp_dir().join(format!("catalogue-reports-{}-{nonce}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let nested = dir.join("sub");
    fs::create_dir(&nested).unwrap();
    let a = dir.join("a.JSON");
    let b = nested.join("b.json");
    for p in [&a, &b, &dir.join(".hidden.json"), &dir.join("readme.txt")] {
        fs::write(p, b"{}").unwrap();
    }
    let found = distinct_reports(&[&dir, &nested, &b]).unwrap();
    assert_eq!(found, vec![(a, false), (b, true)]);
    assert!(distinct_reports(&[&dir, &dir.join("absent")]).is_err());
    fs::remove_dir_all(dir).unwrap();
}
