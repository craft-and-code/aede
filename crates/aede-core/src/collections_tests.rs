use super::*;
#[test]
fn intelligent_rule_replacement_refuses_empty_invalid_and_manual_definitions() {
    for rule in ["", " ", "title:"] {
        assert!(validate_smart_rule(rule).is_err(), "{rule}");
    }
    assert!(validate_smart_rule(&"a".repeat(8193)).is_err());
    let manual = ManualCollection::default().encode().unwrap();
    assert!(validate_smart_rule(&manual).is_err());
    assert!(replace_smart_rule(&manual, "loved").is_err());
    assert_eq!(replace_smart_rule("genre:Jazz", "loved").unwrap(), "loved");
    assert_eq!(
        replace_smart_rule("invalid legacy rule:", "played:>=0").unwrap(),
        "played:>=0"
    );
}
