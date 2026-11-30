use super::*;

#[test]
fn source_filter_preflight_binds_known_speaker_roles_and_refuses_disabled_processors() {
    let rear = PcmFormat::with_layout(96000, crate::ChannelLayout::Mask(0x3f)).unwrap();
    let mut profile =
        crate::multichannel::Profile::identity(crate::ChannelLayout::Mask(0x60f)).unwrap();
    profile.enabled = true;
    assert!(PcmSession::validate_source_filter(rear, Some(&profile)).is_err());
    let mut session = PcmSession::new(rear, 96000, ToneControls::FLAT).unwrap();
    assert!(session.set_source_filter(Some(profile)).is_err());
    let disabled = crate::multichannel::Profile::identity(rear.layout()).unwrap();
    assert!(PcmSession::validate_source_filter(rear, Some(&disabled)).is_err());

    let center = PcmFormat::with_layout(96000, crate::ChannelLayout::Mask(0x4)).unwrap();
    let mut mono = crate::multichannel::Profile::identity(crate::ChannelLayout::MONO).unwrap();
    mono.enabled = true;
    let mut session = PcmSession::new(center, 96000, ToneControls::FLAT).unwrap();
    session.set_source_filter(Some(mono)).unwrap();
    session.begin_track(3, 0.).unwrap();
    assert_eq!(
        session
            .push_source(&[0.125 + 2_f64.powi(-45)])
            .unwrap()
            .samples,
        [0.125 + 2_f64.powi(-45)]
    );
    session.end_track().unwrap();
    assert!(session.finish().unwrap().samples.is_empty());
    assert_eq!(session.input_format(), center);
    assert_eq!(session.output_format(), center);
}

#[test]
fn unchanged_album_filters_are_identical_across_arbitrary_natural_track_cuts() {
    let format = PcmFormat::new(48000, 2).unwrap();
    let mut profile = crate::multichannel::Profile::identity(format.layout()).unwrap();
    profile.enabled = true;
    for channel in &mut profile.channels {
        channel.equalizer.enabled = true;
        channel.equalizer.bands[0].enabled = true;
        channel.equalizer.bands[0].gain_db = 6.;
    }
    let input: Vec<f64> = (0..8192).map(|n| (n as f64 * 0.027).sin() * 0.2).collect();
    let render = |split: bool| {
        let mut session = PcmSession::unclipped(format, 44100, ToneControls::FLAT).unwrap();
        let mut result = Vec::new();
        let chunks: Vec<&[f64]> = if split {
            vec![&input[..1234], &input[1234..5678], &input[5678..]]
        } else {
            vec![&input]
        };
        for (token, chunk) in chunks.into_iter().enumerate() {
            session.set_source_filter(Some(profile.clone())).unwrap();
            session.begin_track(token, 0.).unwrap();
            result.extend_from_slice(session.push_source(chunk).unwrap().samples);
            result.extend_from_slice(session.end_track().unwrap().samples);
        }
        result.extend_from_slice(session.finish().unwrap().samples);
        result
    };
    assert_eq!(render(true), render(false));
}

#[test]
fn unbound_visits_restore_unfiltered_pcm_and_invalid_filters_do_not_replace_state() {
    let format = PcmFormat::new(48000, 2).unwrap();
    let mut session = PcmSession::unclipped(format, 48000, ToneControls::FLAT).unwrap();
    let mut profile = crate::multichannel::Profile::identity(format.layout()).unwrap();
    profile.enabled = true;
    for channel in &mut profile.channels {
        channel.equalizer.enabled = true;
        channel.equalizer.bands[0].gain_db = 6.;
    }
    session.set_source_filter(Some(profile.clone())).unwrap();
    session.begin_track(1, 0.).unwrap();
    assert!(session.set_source_filter(None).is_err());
    session.push_source(&[0.25, -0.25, 0.1, -0.1]).unwrap();
    session.end_track().unwrap();
    let mut invalid = profile.clone();
    invalid.matrix[0][0] = 0.5;
    assert!(session.set_source_filter(Some(invalid)).is_err());
    assert_eq!(
        session.source_filter.as_ref().map(|(p, _)| p),
        Some(&profile)
    );
    session.set_source_filter(None).unwrap();
    session.begin_track(2, 0.).unwrap();
    let input = [0.2, -0.3, 0.5, -0.1];
    assert_eq!(session.push_source(&input).unwrap().samples, input);
}
