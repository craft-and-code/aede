use super::*;
#[test]
fn verbose_output_has_an_explicit_bounded_tail_and_invalid_utf8_is_labelled() {
    let mut output = Output::default();
    output.append(&vec![b'a'; LIMIT]);
    output.append(&[0xff, b'z']);
    let result = output.snapshot();
    assert_eq!(output.bytes.len(), LIMIT);
    assert_eq!(result["bytes"], LIMIT + 2);
    assert_eq!(result["truncated"], true);
    assert_eq!(result["lossy_utf8"], true);
    assert!(result["text"].as_str().unwrap().ends_with('z'));
}
