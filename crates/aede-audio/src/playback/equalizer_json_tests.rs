use super::*;

use serde_json::json;
#[test]
fn variable_count_and_hidden_bands_round_trip_without_dropping_settings() {
    let mut profile = EqualizerProfile {
        enabled: true,
        ..Default::default()
    };
    profile.bands.resize(MAX_BANDS, Band::default());
    profile.bands[15].gain_db = -3.;
    for count in [1, 8, 10, 16, 32] {
        profile.band_count = count;
        let parsed = parse(Some(&value(&profile))).unwrap();
        assert_eq!(parsed, profile);
        assert_eq!(parsed.bands[15].gain_db, -3.);
    }
    assert_eq!(parse(None).unwrap(), EqualizerProfile::default());
}
#[test]
fn malformed_bands_and_unknown_fields_are_never_silently_accepted() {
    let source = value(&EqualizerProfile::default());
    for change in [
        json!({"band_count":0}),
        json!({"band_count":33}),
        json!({"enabled":"yes"}),
        json!({"bands":[]}),
        json!({"unknown":true}),
    ] {
        let mut bad = source.clone();
        for (k, v) in change.as_object().unwrap() {
            bad[k] = v.clone();
        }
        assert!(parse(Some(&bad)).is_err());
    }
    for (key, value) in [
        ("frequency_hz", json!(0)),
        ("frequency_hz", json!(96001)),
        ("gain_db", json!(25)),
        ("q", json!(0)),
        ("kind", json!("unknown")),
        ("enabled", json!(null)),
        ("unknown", json!(1)),
    ] {
        let mut bad = source.clone();
        bad["bands"][0][key] = value;
        assert!(parse(Some(&bad)).is_err(), "{key}");
    }
}
#[test]
fn out_of_range_transport_controls_cannot_round_into_valid_settings() {
    for (key, number) in [
        ("frequency_hz", 9.99999999),
        ("frequency_hz", 96000.0001),
        ("gain_db", 24.000000001),
        ("gain_db", -24.000000001),
        ("q", 0.099999999),
        ("q", 20.0000001),
    ] {
        let mut raw = value(&EqualizerProfile::default());
        raw["bands"][0][key] = json!(number);
        assert!(parse(Some(&raw)).is_err(), "accepted {key}: {number}");
    }
    let mut raw = value(&EqualizerProfile::default());
    raw["bands"][0]["kind"] = json!("notch");
    raw["bands"][0]["gain_db"] = json!(1e-100);
    assert!(parse(Some(&raw)).is_err());
}
