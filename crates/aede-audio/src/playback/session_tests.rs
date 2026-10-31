use super::*;
use crate::dsp::effects::{Impulse, Profile};
#[test]
fn one_session_preserves_natural_join_samples_and_separates_tail_from_source_time() {
    let source: Vec<f32> = (0..2002).map(|n| 0.1 * (n as f32 * 0.13).sin()).collect();
    let render = |cuts: &[usize]| {
        let profile = PlaybackProfile {
            effects: Profile {
                ceiling_db: Some(-1.),
                crossfeed: 0.5,
                impulse: Some(std::sync::Arc::new(
                    Impulse::new(48000, 1, &[0.5, 0.25, 0.125]).unwrap(),
                )),
                ..Default::default()
            },
            ..PlaybackProfile::neutral()
        };
        let mut session =
            PlaybackSession::new(PcmFormat::new(44100, 2).unwrap(), 48000, profile, 0.5).unwrap();
        let mut output = Vec::new();
        let mut endings = Vec::new();
        let mut tail = 0;
        let mut start = 0;
        let mut collect = |block: PlaybackBlock<'_>| {
            tail += block.tail_samples.len() / 2;
            output.extend_from_slice(block.samples);
            endings.extend(
                block
                    .spans
                    .iter()
                    .filter(|span| span.complete)
                    .map(|span| span.token),
            );
        };
        for (token, &end) in cuts.iter().enumerate() {
            session
                .begin_track(
                    token,
                    SourceGain::Unprocessed {
                        gain_db: 0.,
                        peak: Some(0.1),
                    },
                )
                .unwrap();
            collect(session.push_source(&source[start..end], 0.5).unwrap());
            collect(session.end_track(0.5).unwrap());
            start = end;
        }
        collect(session.finish(0.5).unwrap());
        assert!(session.finish(0.5).unwrap().samples.is_empty());
        (output, endings, tail)
    };
    let (whole, _, tail) = render(&[source.len()]);
    let (split, endings, split_tail) = render(&[1000, source.len()]);
    assert_eq!(whole, split);
    assert_eq!(endings, vec![0, 1]);
    assert_eq!(tail, 2);
    assert_eq!(split_tail, 2);
    assert_eq!(
        whole.len() / 2,
        (source.len() / 2 * 48000).div_ceil(44100) + 2
    );
}
#[test]
fn local_and_already_normalized_remote_sources_render_identically() {
    let profile = PlaybackProfile {
        preamp: -3.,
        effects: Profile {
            ceiling_db: Some(-1.),
            ..Default::default()
        },
        ..PlaybackProfile::neutral()
    };
    let render = |remote: bool| {
        let mut s = PlaybackSession::new(
            PcmFormat::new(48000, 2).unwrap(),
            48000,
            profile.clone(),
            0.5,
        )
        .unwrap();
        let gain = if remote {
            SourceGain::AlreadyApplied { peak: Some(0.125) }
        } else {
            SourceGain::Unprocessed {
                gain_db: 20. * 0.5_f32.log10(),
                peak: Some(0.25),
            }
        };
        s.begin_track(1, gain).unwrap();
        let samples = vec![if remote { 0.125 } else { 0.25 }; 2000];
        let mut out = s.push_source(&samples, 0.5).unwrap().samples.to_vec();
        out.extend(s.end_track(0.5).unwrap().samples);
        out.extend(s.finish(0.5).unwrap().samples);
        out
    };
    assert_eq!(render(false), render(true));
}
#[test]
fn empty_and_short_source_visits_complete_once_without_inventing_audio() {
    let profile = PlaybackProfile {
        effects: Profile {
            impulse: Some(std::sync::Arc::new(
                Impulse::new(48000, 1, &[1., 0.5]).unwrap(),
            )),
            ..Default::default()
        },
        ..PlaybackProfile::neutral()
    };
    let mut s =
        PlaybackSession::new(PcmFormat::new(48000, 2).unwrap(), 48000, profile, 1.).unwrap();
    s.begin_track(
        1,
        SourceGain::Unprocessed {
            gain_db: 0.,
            peak: None,
        },
    )
    .unwrap();
    assert!(s.end_track(1.).unwrap().samples.is_empty());
    let end = s.finish(1.).unwrap();
    assert!(end.samples.is_empty());
    assert_eq!(end.spans.iter().filter(|p| p.complete).count(), 1);
}

#[test]
fn diagnostics_report_applied_local_source_gain_and_post_volume_input() {
    let format = crate::dsp::PcmFormat::new(48000, 2).unwrap();
    let mut profile = PlaybackProfile::neutral();
    profile.preamp = -6.;
    let mut session = PlaybackSession::new(format, 48000, profile, 0.5).unwrap();
    session
        .begin_track(
            0,
            SourceGain::Unprocessed {
                gain_db: 0.,
                peak: Some(0.25),
            },
        )
        .unwrap();
    session.push_source(&vec![0.25; 4800], 0.5).unwrap();
    let d = session.diagnostics();
    assert_eq!(d.source_gain_db, Some(-6.));
    assert!(d.measured_peak);
    assert!((d.input_peak[0] - 0.25 * 0.5 * 10_f32.powf(-6. / 20.)).abs() < 1e-7);
}

#[test]
fn scheduling_settings_do_not_change_legacy_source_gain_or_pcm() {
    let base = PlaybackProfile {
        normalize: super::super::Normalization::Off,
        preamp: 6.,
        ..Default::default()
    };
    let render = |profile: PlaybackProfile| {
        let mut s =
            PlaybackSession::new(PcmFormat::new(48000, 2).unwrap(), 48000, profile, 0.5).unwrap();
        s.begin_track(
            1,
            SourceGain::Unprocessed {
                gain_db: 0.,
                peak: Some(0.8),
            },
        )
        .unwrap();
        let mut out = s
            .push_source(&[0.2, -0.2, 0.8, -0.8], 0.5)
            .unwrap()
            .samples
            .to_vec();
        out.extend(s.end_track(0.5).unwrap().samples);
        out.extend(s.finish(0.5).unwrap().samples);
        out
    };
    let expected = render(base.clone());
    assert!(expected[0] > 0.19);
    for settings in [
        super::super::RenderSettings {
            buffer_ms: 2000,
            ..Default::default()
        },
        super::super::RenderSettings {
            output_rate: Some(48000),
            quality: crate::dsp::ResamplingQuality::High,
            ..Default::default()
        },
        super::super::RenderSettings {
            target_lufs: -23.,
            ..Default::default()
        },
    ] {
        let mut p = base.clone();
        p.render = settings;
        assert_eq!(
            render(p),
            expected,
            "scheduling and inactive targets must not enable extra attenuation"
        );
    }
}
