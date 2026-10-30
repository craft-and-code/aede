use super::*;
const TEXT: &str = "Preamp: -6.25 dB\nFilter 1: ON LSC Fc 120 Hz Gain 4.5 dB Q 0.7\nFilter 2: OFF PK Fc 1700 Hz Gain -3.25 dB Q 1.8\nFilter 3: ON HSC Fc 8500 Hz Gain -2 dB Q 0.8\n";
#[test]
fn explicit_parametric_controls_and_bypassed_slots_are_preserved() {
    let parsed = AutoEqSettings::parse(TEXT).unwrap();
    assert_eq!(parsed.preamp, -6.25);
    assert_eq!(parsed.bands.len(), 3);
    assert_eq!(parsed.bands[0].kind, FilterKind::LowShelf);
    assert_eq!(parsed.bands[0].frequency_hz, 120.);
    assert_eq!(parsed.bands[0].gain_db, 4.5);
    assert!(!parsed.bands[1].enabled);
    assert_eq!(parsed.bands[1].q, 1.8);
    assert_eq!(parsed.bands[2].kind, FilterKind::HighShelf);
    assert!(AutoEqSettings::parse(&format!("\u{feff}{}", TEXT.replace('\n', "\r\n"))).is_ok());
}
#[test]
fn malformed_unsupported_or_oversized_inputs_never_partly_import() {
    for bad in [
        TEXT.replace("Preamp: -6.25 dB", ""),
        format!("{TEXT}Preamp: 0 dB"),
        TEXT.replace("Filter 2:", "Filter 1:"),
        TEXT.replace("LSC", "LS"),
        TEXT.replace("Hz", "kHz"),
        TEXT.replace("Q 1.8", "BW Oct 1.8"),
        TEXT.replace("-6.25", "-12.00000001"),
        TEXT.replace("4.5", "24.00000001"),
        TEXT.replace("120 Hz", "NaN Hz"),
        TEXT.replace("Q 0.7", "Q 0.0999999999"),
        format!("{TEXT}Channel: L"),
        "x".repeat(MAX_AUTOEQ_BYTES + 1),
    ] {
        assert!(AutoEqSettings::parse(&bad).is_err(), "{bad:.80}");
    }
    let filters = (1..=33)
        .map(|i| format!("Filter {i}: ON PK Fc 1000 Hz Gain 0 dB Q 1\n"))
        .collect::<String>();
    assert!(AutoEqSettings::parse(&format!("Preamp: 0 dB\n{filters}")).is_err());
}
#[test]
fn import_retains_other_modes_channel_and_ir_and_derives_edit_status() {
    use crate::dsp::{effects::Impulse, equalizer::EqualizerProfile};
    let mut base = PlaybackProfile::neutral();
    base.effects.equalizer.channels_linked = false;
    base.effects.equalizer.right = Some(Box::new(EqualizerProfile {
        enabled: true,
        ..Default::default()
    }));
    base.effects.equalizer.graphic.third[4] = 2.;
    base.effects.impulse = Some(Arc::new(Impulse::new(48000, 1, &[1.]).unwrap()));
    assert!(
        base.import_autoeq(TEXT, 0, Default::default(), false)
            .is_err()
    );
    let imported = base
        .import_autoeq(
            TEXT,
            0,
            CorrectionMetadata {
                headphone: Some("Studio example".into()),
                ..Default::default()
            },
            true,
        )
        .unwrap();
    assert_eq!(imported.preamp, -6.25);
    assert_eq!(imported.effects.equalizer.band_count, 3);
    assert_eq!(
        imported.effects.equalizer.graphic,
        base.effects.equalizer.graphic
    );
    assert_eq!(
        imported.effects.equalizer.right,
        base.effects.equalizer.right
    );
    assert!(Arc::ptr_eq(
        imported.effects.impulse.as_ref().unwrap(),
        base.effects.impulse.as_ref().unwrap()
    ));
    let origin = imported.corrections[0].as_ref().unwrap();
    assert!(!origin.user_edited(&imported, 0));
    let mut edited = imported.clone();
    edited.effects.equalizer.bands[0].gain_db += 1.;
    assert!(origin.user_edited(&edited, 0));
    assert_eq!(base.preamp, 0.);
}

#[test]
fn imported_preamp_is_applied_once_to_raw_and_already_normalized_sources() {
    use super::super::SourceGain;
    let profile = PlaybackProfile::neutral()
        .import_autoeq(
            "Preamp: -6 dB\nFilter 1: ON PK Fc 1000 Hz Gain 0 dB Q 1",
            0,
            Default::default(),
            false,
        )
        .unwrap();
    let remote = profile
        .prepare(48000, SourceGain::AlreadyApplied { peak: Some(0.25) })
        .unwrap();
    let raw = profile
        .prepare(
            48000,
            SourceGain::Unprocessed {
                gain_db: 3.,
                peak: Some(0.25),
            },
        )
        .unwrap();
    assert_eq!(remote.gain_db, -6.);
    assert_eq!(raw.gain_db, -3.);
}
