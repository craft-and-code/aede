use super::*;
use crate::dsp::equalizer::{EqualizerProfile, Mode};
#[test]
fn portable_and_legacy_projections_preserve_all_inactive_equalizer_state() {
    let mut profile = PlaybackProfile::default();
    let mut right = EqualizerProfile {
        enabled: true,
        mode: Mode::Graphic15,
        ..Default::default()
    };
    right.graphic.two_thirds[7] = -5.;
    profile.effects.equalizer = EqualizerProfile {
        enabled: true,
        mode: Mode::Graphic31,
        channels_linked: false,
        right: Some(Box::new(right)),
        ..Default::default()
    };
    profile.effects.equalizer.graphic.third[17] = 6.;
    let document = profile.document().unwrap();
    assert_eq!(
        PlaybackProfile::parse(&document).unwrap().effects.equalizer,
        profile.effects.equalizer
    );
    let legacy = profile.value();
    assert!(legacy["equalizer"].get("mode").is_none());
    let changed = profile
        .merge(&json!({"bass":2,"equalizer":legacy["equalizer"]}))
        .unwrap();
    assert_eq!(changed.effects.equalizer, profile.effects.equalizer);
    let parametric = changed
        .merge(&json!({"equalizer":{"mode":"parametric","channels_linked":true}}))
        .unwrap();
    assert_eq!(parametric.effects.equalizer.graphic.third[17], 6.);
    assert_eq!(
        parametric
            .effects
            .equalizer
            .right
            .as_ref()
            .unwrap()
            .graphic
            .two_thirds[7],
        -5.
    );
}
#[test]
fn view_uses_exact_rust_coefficients_and_refuses_invalid_channel_documents() {
    let mut profile = PlaybackProfile::default();
    profile.effects.equalizer.enabled = true;
    profile.effects.equalizer.mode = Mode::Graphic31;
    profile.effects.equalizer.graphic.third[17] = 6.;
    let view = profile.equalizer_view(48000).unwrap();
    assert_eq!(view["response"]["sample_rate"], 48000);
    assert_eq!(
        view["response"]["channels"][0]["bands"]
            .as_array()
            .unwrap()
            .len(),
        31
    );
    assert_eq!(
        view["response"]["frequencies_hz"].as_array().unwrap().len(),
        256
    );
    assert!(profile.equalizer_view(32000).is_ok());
    profile.effects.equalizer.graphic.third[30] = 2.;
    assert!(profile.equalizer_view(32000).is_err());
    let source = profile.document().unwrap();
    for patch in [
        json!({"channels_linked":false}),
        json!({"mode":"other"}),
        json!({"graphic":{"third":[0]}}),
        json!({"graphic":{"octave":[24.000000001,0,0,0,0,0,0,0,0,0]}}),
    ] {
        let mut bad = source.clone();
        for (k, v) in patch.as_object().unwrap() {
            bad["equalizer"][k] = v.clone();
        }
        assert!(PlaybackProfile::parse(&bad).is_err());
    }
    let mut nested = source.clone();
    nested["equalizer"]["right"] = source["equalizer"].clone();
    nested["equalizer"]["right"]["right"] = source["equalizer"].clone();
    assert!(PlaybackProfile::parse(&nested).is_err());
}
