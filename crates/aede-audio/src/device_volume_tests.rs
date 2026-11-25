use super::*;
#[test]
fn invalid_gain_is_refused_before_resolving_or_touching_any_device() {
    for gain in [-1., 1.01, f32::NAN, f32::INFINITY] {
        assert!(
            set("", "", gain)
                .unwrap_err()
                .contains("between zero and one")
        );
    }
    for gain in [0., 0.5, 1.] {
        valid_scalar(gain).unwrap();
    }
}
#[test]
fn original_word_and_control_character_selectors_never_reach_a_driver() {
    for id in [
        "@dop/coreaudio:one",
        "@integer/wasapi:one",
        "coreaudio:one\0two",
    ] {
        assert!(read(id).unwrap_err().contains("Unsupported"));
    }
}
