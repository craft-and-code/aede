use super::*;
#[test]
fn room_preview_preserves_evidence_other_speaker_and_requires_convolution_consent() {
    let base = PlaybackProfile::neutral();
    let measurement = (0..100)
        .map(|i| {
            let f = 20. * 1000_f64.powf(f64::from(i) / 99.);
            format!(
                "{f} {}\n",
                70. + 6. * (-((f / 200.).log2() / 0.5).powi(2)).exp()
            )
        })
        .collect::<String>();
    let request = json!({"action":"room_preview","sample_rate":48000,"channel":1,"text":measurement,"source":"user_import","target":target_value(Target::default())});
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
