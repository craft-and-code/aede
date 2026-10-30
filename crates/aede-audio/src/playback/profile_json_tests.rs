use super::super::PlaybackProfile;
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
