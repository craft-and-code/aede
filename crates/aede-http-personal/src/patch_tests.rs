use super::*;
use serde_json::{from_str, json};
#[test]
fn omission_clear_and_assignment_are_distinct() {
    #[derive(Deserialize)]
    struct Request {
        #[serde(default)]
        rating: Field<u8>,
    }
    for (body, expected) in [
        (json!({}), Field::Missing),
        (json!({"rating":null}), Field::Value(None)),
        (json!({"rating":5}), Field::Value(Some(5))),
    ] {
        assert_eq!(
            serde_json::from_value::<Request>(body).unwrap().rating,
            expected
        );
    }
    assert!(from_str::<Request>(r#"{"rating":null,"rating":4}"#).is_err());
}
#[test]
fn validate_only_supplied_fields_and_bound_utf8_bytes() {
    use Field::{Missing, Value};
    let check = validate_annotation;
    assert!(
        check(
            &Value(Some(false)),
            &Value(None),
            &Value(None),
            &Value(None)
        )
        .is_ok()
    );
    assert!(check(&Value(None), &Missing, &Missing, &Missing).is_err());
    for stars in [0, 6] {
        assert!(check(&Missing, &Value(Some(stars)), &Missing, &Missing).is_err());
    }
    assert!(check(&Missing, &Missing, &Value(Some(" ".into())), &Missing).is_err());
    assert!(validate_tags(&["é".repeat(128)]).is_ok());
    assert!(validate_tags(&["é".repeat(129)]).is_err());
    assert!(validate_tags(&["a".into(), "a".into()]).is_err());
    assert!(validate_tags(&["a\0".into()]).is_err());
    assert!(validate_tags(&(0..101).map(|i| i.to_string()).collect::<Vec<_>>()).is_err());
}
