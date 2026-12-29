use super::super::{AlbumProfile, PlaybackProfile};
use serde_json::json;
#[test]
fn portable_profiles_round_trip_inline_stereo_and_mono_ir_without_leaking_paths() {
    for channels in [1, 2] {
        let mut profile = PlaybackProfile::neutral();
        profile.effects.impulse = Some(std::sync::Arc::new(
            crate::dsp::effects::Impulse::new(48000, channels, &[0.5, 0.25]).unwrap(),
        ));
        let document = profile.document().unwrap();
        let restored = PlaybackProfile::from_json(&document.to_string()).unwrap();
        assert_eq!(restored, profile);
        assert!(restored.value().get("impulse").is_none());
        assert_eq!(restored.document().unwrap(), document);
        let modified = restored.merge(&json!({"bass":2.})).unwrap();
        assert_eq!(modified.effects.impulse, profile.effects.impulse);
        assert!(!modified.legacy);
        assert!(restored.merge(&json!({"version":2})).is_err());
    }
}
#[test]
fn version_legacy_and_resource_limits_are_explicit() {
    let legacy = PlaybackProfile::default();
    assert!(PlaybackProfile::parse(&legacy.value()).unwrap().legacy);
    assert_eq!(
        PlaybackProfile::parse(&legacy.document().unwrap()).unwrap(),
        legacy
    );
    for patch in [
        json!({"version":2}),
        json!({"version":1.5}),
        json!({"processing":"shared"}),
        json!({"impulse":"private.wav"}),
        json!({"unknown":1}),
        json!({"crossfeed":1.00000001}),
        json!({"bass":12.000000001}),
    ] {
        let mut value = legacy.value();
        for (k, v) in patch.as_object().unwrap() {
            value[k] = v.clone();
        }
        assert!(PlaybackProfile::parse(&value).is_err(), "{value}");
    }
    let mut value = PlaybackProfile::neutral().document().unwrap();
    for impulse in [
        json!({"sample_rate":48000,"channels":3,"samples":[0.]}),
        json!({"sample_rate":48000,"channels":1,"samples":[0.],"path":"private.wav"}),
        json!({"sample_rate":48000,"channels":1,"samples":vec![0.;65537]}),
    ] {
        value["impulse"] = impulse;
        assert!(PlaybackProfile::parse(&value).is_err());
    }
    assert!(PlaybackProfile::from_json(&" ".repeat(4 * 1024 * 1024 + 1)).is_err());
}
#[test]
fn a_versioned_patch_changes_processing_policy_only_when_explicit() {
    let legacy = PlaybackProfile::default();
    let updated = legacy.merge_json(r#"{"version":1,"bass":2}"#).unwrap();
    assert_eq!(updated.bass, 2.);
    assert!(updated.legacy);
    assert_eq!(
        PlaybackProfile::parse(&updated.document().unwrap()).unwrap(),
        updated
    );

    let shared = legacy
        .merge_json(r#"{"version":1,"bass":2,"processing":"shared"}"#)
        .unwrap();
    assert_eq!(shared.bass, updated.bass);
    assert!(!shared.legacy);
}
#[test]
fn profile_json_refuses_repeated_settings_at_each_nesting_level() {
    let profile = PlaybackProfile::neutral();
    let full = r#"{"version":1,"normalize":"off","bass":2,"bass":0,"treble":0,"preamp":0}"#;
    assert!(
        PlaybackProfile::from_json(full)
            .unwrap_err()
            .contains("duplicate")
    );

    let patch = r#"{"render":{"buffer_ms":20,"buffer_m\u0073":40}}"#;
    assert!(profile.merge_json(patch).unwrap_err().contains("duplicate"));
    assert_eq!(profile.merge_json(r#"{"bass":2}"#).unwrap().bass, 2.);

    let album = r#"{"version":1,"equalizer":{"enabled":true,"enabled":false},"preamp":0}"#;
    assert!(
        AlbumProfile::parse(album)
            .unwrap_err()
            .contains("duplicate")
    );

    let operation = r#"{"action":"render_patch","sample_rate":48000,"settings":{"buffer_ms":20,"buffer_ms":40}}"#;
    assert!(
        profile
            .editor_operation(operation)
            .unwrap_err()
            .contains("duplicate")
    );
}

#[test]
fn profile_file_loading_is_bounded_and_refuses_symlinks() {
    let path = std::env::temp_dir().join(format!("aede-profile-{}.json", std::process::id()));
    let document = PlaybackProfile::neutral().document().unwrap();
    std::fs::write(&path, document.to_string()).unwrap();
    assert_eq!(
        PlaybackProfile::load(&path).unwrap().document().unwrap(),
        document
    );
    #[cfg(unix)]
    {
        let link = path.with_extension("link");
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert!(PlaybackProfile::load(&link).is_err());
        std::fs::remove_file(link).unwrap();
    }
    std::fs::write(&path, vec![b' '; 4 * 1024 * 1024 + 1]).unwrap();
    assert!(PlaybackProfile::load(&path).is_err());
    std::fs::remove_file(path).unwrap();
}

#[test]
fn advanced_crossfeed_is_portable_retained_by_legacy_patches_and_strict_before_narrowing() {
    let mut doc = PlaybackProfile::neutral().document().unwrap();
    doc["crossfeed"] = json!(0.8);
    doc["crossfeed_config"] = json!({"cutoff_hz":900,"feed_db":6,"direct_db":null});
    let profile = PlaybackProfile::parse(&doc).unwrap();
    assert_eq!(
        PlaybackProfile::parse(&profile.document().unwrap()).unwrap(),
        profile
    );
    let patched = profile.merge(&json!({"bass":2})).unwrap();
    assert_eq!(
        patched.effects.crossfeed_config,
        profile.effects.crossfeed_config
    );
    assert_eq!(patched.effects.crossfeed, 0.8);
    for bad in [
        json!({"cutoff_hz":2000.000001,"feed_db":6}),
        json!({"cutoff_hz":700,"feed_db":2.99999999}),
        json!({"cutoff_hz":700,"feed_db":6,"direct_db":3.00000001}),
        json!({"cutoff_hz":700,"feed_db":6,"delay":2}),
    ] {
        doc["crossfeed_config"] = bad;
        assert!(PlaybackProfile::parse(&doc).is_err());
    }
}

#[test]
fn silent_diagnostics_are_nullable_db_values_without_json_infinity() {
    let post = crate::playback::PostProcessor::new(
        48000,
        crate::dsp::effects::Profile {
            ceiling_db: Some(-1.),
            ..Default::default()
        },
        1.,
    )
    .unwrap();
    let value = crate::playback::diagnostics_json(&post.diagnostics());
    assert_eq!(value["input_rms_dbfs"], json!([null, null]));
    assert!(value["limiter"]["input_peak_dbtp"].is_null());
    assert!(value["limiter"]["output_peak_dbtp"].is_null());
    assert_eq!(value["limiter_latency_frames"], 304);
    assert_eq!(value["stage"], "produced_pcm");
}
#[test]
fn delayed_crossfeed_and_eq_compensation_round_trip_and_survive_unrelated_legacy_patches() {
    let mut profile = PlaybackProfile::neutral();
    profile.effects.crossfeed = 0.6;
    profile.effects.crossfeed_config.delay_us = 375.5;
    profile.effects.crossfeed_config.slope_db_oct = 24;
    profile.effects.equalizer_compensation = true;
    let document = profile.document().unwrap();
    let restored = PlaybackProfile::parse(&document).unwrap();
    assert_eq!(restored, profile);
    let patched = profile
        .merge(&json!({"normalize":"off","bass":1,"treble":0,"preamp":0}))
        .unwrap();
    assert!(patched.effects.equalizer_compensation);
    assert_eq!(
        patched.effects.crossfeed_config,
        profile.effects.crossfeed_config
    );
    let old=PlaybackProfile::parse(&json!({"version":1,"normalize":"off","bass":0,"treble":0,"preamp":0,"crossfeed_config":{"cutoff_hz":700,"feed_db":4.5,"direct_db":null}})).unwrap();
    assert_eq!(old.effects.crossfeed_config.delay_us, 0.);
    assert_eq!(old.effects.crossfeed_config.slope_db_oct, 6);
    assert!(!old.effects.equalizer_compensation);
    for (key, bad) in [
        ("delay_us", json!(-1)),
        ("delay_us", json!(2001)),
        ("slope_db_oct", json!(18)),
        ("slope_db_oct", json!(12.5)),
        ("slope_db_oct", json!(268)),
    ] {
        let mut invalid = document.clone();
        invalid["crossfeed_config"][key] = bad;
        assert!(PlaybackProfile::parse(&invalid).is_err());
    }
    let mut invalid = document;
    invalid["equalizer_compensation"] = json!(1);
    assert!(PlaybackProfile::parse(&invalid).is_err());
}
