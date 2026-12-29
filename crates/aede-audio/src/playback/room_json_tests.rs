use super::*;

fn room_preview_request(channel: usize) -> Value {
    let measurement = (0..100)
        .map(|i| {
            let f = 20. * 1000_f64.powf(f64::from(i) / 99.);
            format!(
                "{f} {}\n",
                70. + 6. * (-((f / 200.).log2() / 0.5).powi(2)).exp()
            )
        })
        .collect::<String>();
    json!({"action":"room_preview","sample_rate":48000,"channel":channel,"text":measurement,"source":"user_import","target":target_value(Target::default())})
}

#[test]
fn room_preview_preserves_evidence_other_speaker_and_requires_convolution_consent() {
    let base = PlaybackProfile::neutral();
    let request = room_preview_request(1);
    let reply = base.editor_operation(&request.to_string()).unwrap();
    let next = PlaybackProfile::parse(&reply["profile"]).unwrap();
    assert!(next.room_corrections[0].is_none());
    assert!(next.room_corrections[1].is_some());
    assert_eq!(reply["view"]["room_corrections"][1]["user_edited"], false);
    assert!(!next.effects.equalizer.channels_linked);
    assert!(next.effects.equalizer.right.as_ref().unwrap().enabled);
    assert_eq!(next.effects.equalizer.bands, base.effects.equalizer.bands);
    assert_eq!(
        next,
        PlaybackProfile::parse(&next.document().unwrap()).unwrap()
    );
    assert_eq!(
        next.merge(&json!({"bass":1.})).unwrap().room_corrections,
        next.room_corrections
    );
    let mut with_ir = base.clone();
    with_ir.effects.impulse = Some(Arc::new(
        crate::dsp::effects::Impulse::new(48000, 1, &[1.]).unwrap(),
    ));
    assert!(with_ir.editor_operation(&request.to_string()).is_err());
    let mut invalid = request;
    invalid["target"]["unknown"] = json!(1);
    assert!(base.editor_operation(&invalid.to_string()).is_err());
}

#[test]
fn the_first_room_correction_can_target_the_left_speaker() {
    let reply = PlaybackProfile::neutral()
        .editor_operation(&room_preview_request(0).to_string())
        .unwrap();
    let left = PlaybackProfile::parse(&reply["profile"]).unwrap();
    assert!(left.room_corrections[0].is_some());
    assert!(left.room_corrections[1].is_none());
    assert!(!left.effects.equalizer.channel_settings(1).active());
}

#[test]
fn room_correction_does_not_activate_the_other_speakers_saved_curve() {
    use crate::dsp::equalizer::{
        EqualizerProfile, Mode, ParametricEqualizer, PointDirection, PointEdit,
    };

    for (linked, retained_right, channel) in [
        (true, false, 0),
        (true, false, 1),
        (true, true, 0),
        (true, true, 1),
        (false, true, 0),
        (false, true, 1),
    ] {
        let mut base = PlaybackProfile::neutral();
        let eq = &mut base.effects.equalizer;
        eq.channels_linked = linked;
        eq.bands[0].gain_db = 6.;
        if retained_right {
            let mut right = EqualizerProfile {
                enabled: true,
                mode: Mode::Graphic10,
                ..EqualizerProfile::default()
            };
            right.graphic.octave[4] = -9.;
            eq.right = Some(Box::new(right));
        }
        let other = 1 - channel;
        let before = if other == 0 {
            eq.clone()
        } else {
            eq.right.as_deref().unwrap_or(eq).clone()
        };
        let reply = base
            .editor_operation(&room_preview_request(channel).to_string())
            .unwrap();
        let restored = PlaybackProfile::from_json(&reply["profile"].to_string()).unwrap();
        let eq = &restored.effects.equalizer;
        assert!(eq.channel_enabled(channel));
        assert!(!eq.channel_enabled(other));
        let kept = eq.channel_settings(other);
        assert_eq!(kept.mode, before.mode);
        assert_eq!(kept.bands, before.bands);
        assert_eq!(kept.graphic, before.graphic);
        let response = eq.frequency_response(48_000, 32).unwrap();
        assert!(response.channels[other].sum_db.iter().all(|&db| db == 0.));
        assert!(response.channels[channel].sum_db.iter().any(|&db| db != 0.));

        let mut audio = [0.125; 256];
        ParametricEqualizer::new(48_000, 2, eq)
            .unwrap()
            .process_interleaved(&mut audio)
            .unwrap();
        let (frames, remainder) = audio.as_chunks::<2>();
        assert!(remainder.is_empty());
        assert!(frames.iter().all(|frame| frame[other] == 0.125));
        assert!(frames.iter().any(|frame| frame[channel] != 0.125));
        let edited = eq
            .edit_curve_point(
                48_000,
                other,
                0,
                PointEdit::Key {
                    direction: PointDirection::Up,
                    fine: false,
                    adjust_q: false,
                },
            )
            .unwrap();
        assert!(edited.channel_enabled(other));
    }
}

#[test]
fn autoeq_import_replaces_room_attribution_only_for_the_selected_speaker() {
    let reply = PlaybackProfile::neutral()
        .editor_operation(&room_preview_request(1).to_string())
        .unwrap();
    let right = PlaybackProfile::parse(&reply["profile"]).unwrap();
    let reply = right
        .editor_operation(&room_preview_request(0).to_string())
        .unwrap();
    let both = PlaybackProfile::parse(&reply["profile"]).unwrap();
    assert!(both.room_corrections.iter().all(Option::is_some));

    let imported = both
        .import_autoeq(
            "Preamp: 0 dB\nFilter 1: ON PK Fc 750 Hz Gain 2 dB Q 1",
            1,
            Default::default(),
            false,
        )
        .unwrap();
    assert!(imported.corrections[1].is_some());
    assert!(imported.room_corrections[1].is_none());
    assert_eq!(imported.room_corrections[0], both.room_corrections[0]);
    assert_eq!(
        imported.effects.equalizer.channel_settings(0).bands,
        both.effects.equalizer.channel_settings(0).bands
    );
    assert_eq!(
        PlaybackProfile::parse(&imported.document().unwrap()).unwrap(),
        imported
    );
}

#[test]
fn source_profiles_round_trip_patch_and_refuse_wrong_layout_and_original_bits() {
    let base = PlaybackProfile::neutral();
    let reply = base
        .editor_operation(r#"{"action":"pre_setup","sample_rate":48000,"layout_mask":63}"#)
        .unwrap();
    let p = PlaybackProfile::parse(&reply["profile"]).unwrap();
    let reply=p.editor_operation(r#"{"action":"pre_patch","sample_rate":48000,"settings":{"enabled":true},"channel":2,"channel_settings":{"gain_db":-6,"inverted":true,"delay_ms":3}}"#).unwrap();
    let p = PlaybackProfile::parse(&reply["profile"]).unwrap();
    assert_eq!(
        p,
        p.merge(&json!({"bass":2.}))
            .unwrap()
            .merge(&json!({"bass":0.}))
            .unwrap()
    );
    assert_eq!(p.pre_downmix.as_ref().unwrap().channels[2].gain_db, -6.);
    assert!(p.require_original_bits().is_err());
    assert!(
        crate::playback::PlaybackSession::new(
            crate::dsp::PcmFormat::new(48000, 2).unwrap(),
            48000,
            p.clone(),
            1.
        )
        .is_err()
    );
    let mut invalid = p.document().unwrap();
    invalid["pre_downmix"]["matrix"][0] = json!([1, 0]);
    assert!(PlaybackProfile::parse(&invalid).is_err());
    let mut changed = p.clone();
    Arc::make_mut(changed.pre_downmix.as_mut().unwrap()).channels[0].delay_ms = 1.;
    assert!(p.live_filters(&changed, 48000).unwrap().is_none());
}

#[test]
fn replacing_source_controls_requires_an_explicit_profile_or_null() {
    let mut profile = PlaybackProfile::neutral();
    profile.pre_downmix = Some(Arc::new(
        crate::dsp::multichannel::Profile::identity(crate::dsp::ChannelLayout::STEREO).unwrap(),
    ));
    assert!(
        profile
            .editor_operation(r#"{"action":"pre_replace","sample_rate":48000}"#)
            .is_err()
    );
    let reply = profile
        .editor_operation(r#"{"action":"pre_replace","sample_rate":48000,"profile":null}"#)
        .unwrap();
    assert!(
        PlaybackProfile::parse(&reply["profile"])
            .unwrap()
            .pre_downmix
            .is_none()
    );
}
