use super::*;

#[test]
fn queued_compact_tone_edits_keep_newer_eq_resources_and_source_policy() {
    let base = PlaybackProfile::default().value();
    let mut draft = base.clone();
    draft["bass"] = json!(6);
    let mut current = PlaybackProfile::neutral();
    current.normalize = super::super::Normalization::Track;
    current.preamp = -4.;
    current.effects.equalizer.enabled = true;
    current.effects.equalizer.bands[1].gain_db = 6.;
    current.effects.crossfeed = 0.3;
    current.effects.impulse = Some(std::sync::Arc::new(
        crate::dsp::effects::Impulse::new(48000, 1, &[0.5]).unwrap(),
    ));
    let reply = current
        .editor_operation(
            &json!({"action":"apply_edit","sample_rate":48000,"base":base,"draft":draft})
                .to_string(),
        )
        .unwrap();
    let applied = PlaybackProfile::parse(&reply["profile"]).unwrap();
    assert_eq!(applied.bass, 6.);
    current.bass = 6.;
    assert_eq!(applied, current);
}

#[test]
fn editor_application_changes_only_edited_fields_and_preserves_current_tone() {
    let mut base = PlaybackProfile::neutral();
    base.treble = 11.;
    base.effects.equalizer.enabled = true;
    let mut draft = base.clone();
    draft.effects.equalizer.enabled = true;
    draft.effects.equalizer.bands[1].gain_db = 3.;
    let mut current = base.clone();
    current.treble = -2.;
    current.bass = 4.;
    let request = json!({"action":"apply_edit","sample_rate":48000,"base":base.document().unwrap(),"draft":draft.document().unwrap()});
    let reply = current.editor_operation(&request.to_string()).unwrap();
    let applied = PlaybackProfile::parse(&reply["profile"]).unwrap();
    assert_eq!(applied.treble, -2.);
    assert_eq!(applied.bass, 4.);
    assert_eq!(applied.effects.equalizer, draft.effects.equalizer);
    if let Some(path) = std::env::var_os("AEDE_EQ_LIVE_FIXTURE") {
        std::fs::write(
            path,
            serde_json::to_vec_pretty(&json!({
                "base":base.document().unwrap(),"draft":draft.document().unwrap(),
                "current":current.document().unwrap(),"reply":reply,
                "initial_view":base.equalizer_view(48000).unwrap()
            }))
            .unwrap(),
        )
        .unwrap();
    }

    // Clearing an optional stage is an intentional edit, not a missing patch field.
    base.effects.crossfeed = 0.3;
    current.effects.crossfeed = 0.3;
    draft.effects.crossfeed = 0.;
    let reply = current.editor_operation(&json!({"action":"apply_edit","sample_rate":48000,"base":base.document().unwrap(),"draft":draft.document().unwrap()}).to_string()).unwrap();
    assert_eq!(
        PlaybackProfile::parse(&reply["profile"])
            .unwrap()
            .effects
            .crossfeed,
        0.
    );
}
const TEXT: &str =
    "Preamp: -5 dB\n# Fictional studio example\nFilter 1: ON PK Fc 900 Hz Gain 3 dB Q 1.25";
fn request() -> Value {
    json!({"action":"autoeq_import","sample_rate":48000,"channel":0,"text":TEXT,"metadata":{"headphone":"Studio example","measurement_source":"Example lab","target":"Reference target","source_url":"https://example.invalid/measurement","data_version":"2026-01"}})
}
#[test]
fn imported_provenance_survives_portable_documents_and_legacy_patches() {
    let base = PlaybackProfile::neutral();
    let result = base.editor_operation(&request().to_string()).unwrap();
    let profile = PlaybackProfile::parse(&result["profile"]).unwrap();
    assert_eq!(profile.preamp, -5.);
    assert_eq!(result["profile"]["corrections"][0]["user_edited"], false);
    assert_eq!(
        result["profile"]["corrections"][0]["metadata"]["headphone"],
        "Studio example"
    );
    let changed = profile.merge(&json!({"bass":1})).unwrap();
    assert_eq!(changed.corrections, profile.corrections);
    let edit = json!({"action":"equalizer_point","sample_rate":48000,"channel":0,"band":0,"key":"ArrowUp"});
    let modified = changed.editor_operation(&edit.to_string()).unwrap();
    assert_eq!(modified["profile"]["corrections"][0]["user_edited"], true);
    assert_eq!(modified["profile"]["preamp"], -5.);
    let mut forged = modified["profile"].clone();
    forged["corrections"][0]["user_edited"] = json!(false);
    assert_eq!(
        PlaybackProfile::parse(&forged).unwrap().document().unwrap()["corrections"][0]["user_edited"],
        true
    );
    assert!(base.corrections.iter().all(Option::is_none));
}
#[test]
fn invalid_operations_and_corrupt_attribution_cannot_replace_a_valid_profile() {
    let base = PlaybackProfile::neutral();
    let original = base.document().unwrap();
    for patch in [
        json!({"channel":3}),
        json!({"unknown":true}),
        json!({"sample_rate":0}),
        json!({"metadata":{"source_url":"file:///private/input"}}),
        json!({"text":"Preamp: -4 dB\nFilter 1: ON PK Fc 30000 Hz Gain 4 dB Q 1"}),
    ] {
        let mut v = request();
        for (k, item) in patch.as_object().unwrap() {
            v[k] = item.clone();
        }
        assert!(base.editor_operation(&v.to_string()).is_err());
        assert_eq!(base.document().unwrap(), original);
    }
    assert!(
        base.editor_reply(Some(48000), Some(&request().to_string()))
            .is_err()
    );
    assert!(
        base.editor_operation(&" ".repeat(MAX_EDITOR_REQUEST_BYTES + 1))
            .is_err()
    );
    let result = base.editor_operation(&request().to_string()).unwrap();
    for pointer in [
        "/corrections/0/format",
        "/corrections/0/baseline/bands",
        "/corrections/0/metadata/notes",
    ] {
        let mut corrupted = result["profile"].clone();
        *corrupted.pointer_mut(pointer).unwrap() = json!(false);
        assert!(PlaybackProfile::parse(&corrupted).is_err());
    }
}

#[test]
fn effects_edits_preserve_other_controls_and_validate_the_effective_clock() {
    let base = PlaybackProfile::neutral();
    let a=base.editor_operation(r#"{"action":"effects_patch","sample_rate":48000,"settings":{"crossfeed_config":{"cutoff_hz":900}}}"#).unwrap();
    let next = PlaybackProfile::parse(&a["profile"]).unwrap();
    let b=next.editor_operation(r#"{"action":"effects_patch","sample_rate":48000,"settings":{"crossfeed_config":{"feed_db":6},"crossfeed":1}}"#).unwrap();
    assert_eq!(b["profile"]["crossfeed_config"]["cutoff_hz"], 900.);
    assert_eq!(b["profile"]["crossfeed_config"]["feed_db"], 6.);
    assert_eq!(
        b["view"]["effects"]["crossfeed_presets"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    assert!(next.editor_operation(r#"{"action":"effects_patch","sample_rate":8000,"settings":{"crossfeed":1,"crossfeed_config":{"cutoff_hz":2000,"feed_db":3,"direct_db":0.5}}}"#).is_err());
    assert!(
        base.editor_operation(
            r#"{"action":"crossfeed_preset","sample_rate":48000,"id":"missing"}"#
        )
        .is_err()
    );
    assert!(base.editor_operation(r#"{"action":"effects_patch","sample_rate":48000,"settings":{"impulse":"/private.wav"}}"#).is_err());
}

#[test]
fn editing_effects_retains_the_original_processing_policy() {
    let base = PlaybackProfile::default();
    assert!(base.legacy);
    let reply = base
        .editor_operation(
            r#"{"action":"effects_patch","sample_rate":48000,"settings":{"crossfeed":0.5}}"#,
        )
        .unwrap();
    assert!(PlaybackProfile::parse(&reply["profile"]).unwrap().legacy);
}

#[test]
fn renderer_edits_preserve_the_full_profile_and_preview_the_requested_clock() {
    let base = PlaybackProfile::neutral();
    let request = json!({"action":"render_patch","sample_rate":48000,"settings":{"normalize":"album","target_lufs":-23,"output_rate":44100,"quality":"high","buffer_ms":2000}});
    let reply = base.editor_operation(&request.to_string()).unwrap();
    let profile = PlaybackProfile::parse(&reply["profile"]).unwrap();
    assert_eq!(profile.normalize, super::super::Normalization::Album);
    assert_eq!(profile.render.output_rate, Some(44100));
    assert_eq!(profile.render.buffer_ms, 2000);
    assert_eq!(reply["view"]["effects"]["sample_rate"], 44100);
    assert_eq!(
        profile.merge(&json!({"bass":1})).unwrap().render,
        profile.render
    );
    assert_eq!(base.render, Default::default());
    for settings in [
        json!({"target_lufs":-8.99999999999}),
        json!({"output_rate":44100.0}),
        json!({"buffer_ms":250.1}),
        json!({"quality":"unknown"}),
        json!({"normalize":"unknown"}),
        json!({"extra":1}),
    ] {
        let mut op = request.clone();
        op["settings"] = settings;
        assert!(base.editor_operation(&op.to_string()).is_err());
    }
}

#[test]
fn pointer_q_width_is_shared_and_rejects_mixed_coordinate_requests() {
    let base = PlaybackProfile::neutral();
    let view = base.equalizer_view(48000).unwrap();
    let x = view["handles"][0][0]["q_right"].as_f64().unwrap();
    let request = json!({"action":"equalizer_point","sample_rate":48000,"channel":0,"band":0,"position":{"q_x":x,"q_right":true}});
    let reply = base.editor_operation(&request.to_string()).unwrap();
    let next = PlaybackProfile::parse(&reply["profile"]).unwrap();
    assert!((next.effects.equalizer.bands[0].q - base.effects.equalizer.bands[0].q).abs() < 1e-5);
    let mut mixed = request;
    mixed["position"]["x"] = json!(0.5);
    assert!(base.editor_operation(&mixed.to_string()).is_err());
}

#[test]
fn common_effects_operations_preserve_attributed_autoeq_while_adding_timing_and_level_controls() {
    let imported = PlaybackProfile::neutral()
        .editor_operation(&request().to_string())
        .unwrap();
    let profile = PlaybackProfile::parse(&imported["profile"]).unwrap();
    let changed=profile.editor_operation(&json!({"action":"effects_patch","sample_rate":48000,"settings":{"crossfeed_config":{"delay_us":325.5,"slope_db_oct":24},"equalizer_compensation":true}}).to_string()).unwrap();
    let decoded = PlaybackProfile::parse(&changed["profile"]).unwrap();
    assert_eq!(decoded.corrections, profile.corrections);
    assert_eq!(decoded.preamp, profile.preamp);
    assert_eq!(decoded.effects.crossfeed_config.delay_us, 325.5);
    assert_eq!(decoded.effects.crossfeed_config.slope_db_oct, 24);
    assert!(decoded.effects.equalizer_compensation);
    let inspection = decoded.equalizer_view(48000).unwrap();
    assert_eq!(inspection["effects"]["slopes_db_oct"], json!([6, 12, 24]));
    assert!(
        inspection["effects"]["equalizer_compensation_db"]
            .as_f64()
            .unwrap()
            < 0.
    );
}

#[test]
fn source_channel_edits_use_the_pinned_output_clock_like_other_dsp_edits() {
    let mut base = PlaybackProfile::neutral();
    base.render.output_rate = Some(96000);
    base.effects.equalizer.enabled = true;
    base.effects.equalizer.band_count = 8;
    base.effects
        .equalizer
        .bands
        .resize(8, crate::dsp::equalizer::Band::default());
    base.effects.equalizer.bands[7].frequency_hz = 12000.;
    base.effects.equalizer.bands[7].gain_db = 3.;
    let setup = json!({"action":"pre_setup","sample_rate":8000,"layout_mask":0x63f});
    let created = base.editor_operation(&setup.to_string()).unwrap();
    assert_eq!(created["view"]["response"]["sample_rate"], 96000);
    let next = PlaybackProfile::parse(&created["profile"]).unwrap();
    for request in [
        json!({"action":"pre_patch","sample_rate":8000,"settings":{"enabled":true}}),
        json!({"action":"pre_replace","sample_rate":8000,"profile":created["profile"]["pre_downmix"]}),
        json!({"action":"pre_replace","sample_rate":8000,"profile":null}),
    ] {
        let reply = next.editor_operation(&request.to_string()).unwrap();
        assert_eq!(reply["view"]["response"]["sample_rate"], 96000);
        assert_eq!(reply["profile"]["render"]["output_rate"], 96000);
        assert_eq!(
            reply["profile"]["equalizer"],
            created["profile"]["equalizer"]
        );
    }
}

/// Regenerate the browser's recorded native interactions only when explicitly requested.
#[test]
fn aggregate_curve_editor_preserves_response_and_adds_bounded_points() {
    use crate::dsp::equalizer::{Band, FilterKind};
    let mut base = PlaybackProfile::neutral();
    base.effects.equalizer.enabled = true;
    base.effects.equalizer.band_count = 1;
    base.effects.equalizer.bands = vec![Band::new(FilterKind::Bell, 1000., 3., 1.).unwrap()];
    let add = json!({"action":"equalizer_add","sample_rate":48000,"channel":0,"x":0.5,"y":0.5});
    let reply = base.editor_operation(&add.to_string()).unwrap();
    assert_eq!(reply["profile"]["equalizer"]["band_count"], 2);
    let added = PlaybackProfile::parse(&reply["profile"]).unwrap();
    let point = json!({"action":"equalizer_curve_point","sample_rate":48000,"channel":0,"band":0,"key":"ArrowUp"});
    let moved = base.editor_operation(&point.to_string()).unwrap();
    assert_ne!(
        moved["view"]["response"],
        base.equalizer_view(48000).unwrap()["response"]
    );
    let mut knob = base.clone();
    knob.effects.equalizer.bands[0].gain_db = 3.1;
    let fixture = json!({"document":base.document().unwrap(),"view":base.equalizer_view(48000).unwrap(),"add":{"request":add,"reply":reply},"point":{"request":point,"reply":moved},"knob":{"document":knob.document().unwrap(),"view":knob.equalizer_view(48000).unwrap()}});
    assert!(added.equalizer_view(48000).unwrap()["handles"][0][1]["curve_y"].is_number());
    assert_eq!(base.effects.equalizer.band_count, 1);
    if let Ok(path) = std::env::var("AEDE_EQ_CURVE_FIXTURE") {
        std::fs::write(path, serde_json::to_vec(&fixture).unwrap()).unwrap();
    }
}

#[test]
fn equalizer_defaults_to_six_and_reset_keeps_other_dsp_controls() {
    let mut base = PlaybackProfile::neutral();
    assert_eq!(base.effects.equalizer.band_count, 6);
    base.preamp = -3.;
    base.effects.crossfeed = 0.3;
    base.effects.equalizer.enabled = true;
    base.effects.equalizer.bands[0].gain_db = 5.;
    let reset = base
        .editor_operation(r#"{"action":"equalizer_reset","sample_rate":48000}"#)
        .unwrap();
    let profile = PlaybackProfile::parse(&reset["profile"]).unwrap();
    assert_eq!(profile.effects.equalizer, Default::default());
    assert_eq!(profile.preamp, -3.);
    assert_eq!(profile.effects.crossfeed, 0.3);
    assert_eq!(base.effects.equalizer.bands[0].gain_db, 5.);
    if let Ok(path) = std::env::var("AEDE_EQ_BANDS_FIXTURE") {
        let remove_request =
            json!({"action":"equalizer_remove","sample_rate":48000,"channel":0,"band":0});
        let removed = base.editor_operation(&remove_request.to_string()).unwrap();
        let reset_request = json!({"action":"equalizer_reset","sample_rate":48000});
        let reset = PlaybackProfile::parse(&removed["profile"])
            .unwrap()
            .editor_operation(&reset_request.to_string())
            .unwrap();
        let add_request =
            json!({"action":"equalizer_add","sample_rate":48000,"channel":0,"x":0.5,"y":0.5});
        let added = PlaybackProfile::parse(&reset["profile"])
            .unwrap()
            .editor_operation(&add_request.to_string())
            .unwrap();
        let fixture = json!({"document":base.document().unwrap(),"view":base.equalizer_view(48000).unwrap(),"remove":{"request":remove_request,"reply":removed},"reset":{"request":reset_request,"reply":reset},"add":{"request":add_request,"reply":added}});
        std::fs::write(path, serde_json::to_vec(&fixture).unwrap()).unwrap();
    }
}
#[test]
fn removing_a_band_keeps_retained_slots_and_the_other_channel() {
    use crate::dsp::equalizer::{Band, EqualizerProfile};
    let mut base = PlaybackProfile::neutral();
    base.effects.equalizer = EqualizerProfile {
        enabled: true,
        band_count: 2,
        bands: vec![Band::default(); 3],
        channels_linked: false,
        right: Some(Box::new(EqualizerProfile {
            enabled: true,
            ..Default::default()
        })),
        ..Default::default()
    };
    base.effects.equalizer.bands[2].gain_db = 9.;
    let next = base
        .editor_operation(
            r#"{"action":"equalizer_remove","sample_rate":48000,"channel":0,"band":0}"#,
        )
        .unwrap();
    let next = PlaybackProfile::parse(&next["profile"]).unwrap();
    assert_eq!(next.effects.equalizer.band_count, 1);
    assert_eq!(next.effects.equalizer.bands.len(), 2);
    assert_eq!(next.effects.equalizer.bands[1].gain_db, 9.);
    assert_eq!(next.effects.equalizer.right, base.effects.equalizer.right);
    assert!(
        next.editor_operation(
            r#"{"action":"equalizer_remove","sample_rate":48000,"channel":0,"band":0}"#
        )
        .is_err()
    );
    assert!(
        base.editor_operation(
            r#"{"action":"equalizer_remove","sample_rate":48000,"channel":0,"band":2}"#
        )
        .is_err()
    );
    assert!(
        base.editor_operation(r#"{"action":"equalizer_reset","sample_rate":48000,"unknown":true}"#)
            .is_err()
    );
}
