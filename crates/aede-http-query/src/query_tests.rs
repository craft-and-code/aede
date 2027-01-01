use super::*;

#[test]
fn windows_validate_before_slicing_and_do_not_add_untrusted_numbers() {
    assert_eq!(
        Window::parse(None, None).unwrap(),
        Window {
            offset: 0,
            limit: 50
        }
    );
    for bad in [
        "",
        "-1",
        "+1",
        " 1",
        "1 ",
        "1.0",
        "１２",
        "18446744073709551616",
    ] {
        assert!(Window::parse(Some(bad), None).is_err());
        assert!(Window::parse(None, Some(bad)).is_err());
    }
    for bad in ["0", "201"] {
        assert!(Window::parse(None, Some(bad)).is_err());
    }
    let window = Window::parse(Some("01"), Some("2")).unwrap();
    assert_eq!(window.select(vec![3, 4, 5, 6]), vec![4, 5]);
    assert!(
        Window::parse(Some(&usize::MAX.to_string()), Some("200"))
            .unwrap()
            .select(vec![1])
            .is_empty()
    );
}

#[test]
fn bounds_use_decoded_bytes_and_orders_are_explicit() {
    assert!(bounded_text("é", "q", 2).is_ok());
    assert!(bounded_text("é", "q", 1).is_err());
    assert!(!descending(None).unwrap());
    assert!(!descending(Some("asc")).unwrap());
    assert!(descending(Some("desc")).unwrap());
    assert!(descending(Some("DESC")).is_err());
}
