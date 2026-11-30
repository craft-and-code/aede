use super::*;
use crate::dsp::effects::{Impulse, Profile};
#[test]
fn trailing_empty_visits_keep_the_final_sources_filter_and_causal_tail() {
    let render = |mask, source_rate, rate, empty| {
        let layout = crate::dsp::ChannelLayout::Mask(mask);
        let mut pre = crate::dsp::multichannel::Profile::identity(layout).unwrap();
        pre.enabled = true;
        pre.channels[0].impulse = Some(std::sync::Arc::new(
            Impulse::new(source_rate, 1, &[0.5, 0.25, 0.125]).unwrap(),
        ));
        let profile = PlaybackProfile {
            pre_downmix: Some(std::sync::Arc::new(pre)),
            ..PlaybackProfile::neutral()
        };
        let mut source_filter = crate::dsp::multichannel::Profile::identity(layout).unwrap();
        source_filter.enabled = true;
        source_filter.channels[0].inverted = true;
        source_filter.channels[0].equalizer.enabled = true;
        source_filter.channels[0].equalizer.bands[0].gain_db = 3.;
        let mut session = PlaybackSession::with_output_layout(
            PcmFormat::with_layout(source_rate, layout).unwrap(),
            rate,
            layout,
            profile,
            1.,
        )
        .unwrap();
        session
            .begin_reference_track_filtered(0, Some(0.), None, -18., Some(source_filter))
            .unwrap();
        let width = usize::from(layout.channels());
        let mut source = vec![0.; 97 * width];
        source[96 * width] = 0.125 + 2_f64.powi(-45);
        let mut pcm = Vec::new();
        let mut tails = 0;
        let mut collect = |b: PlaybackBlock<'_>| {
            tails += b.tail_samples.len() / width;
            pcm.extend(b.samples.iter().map(|v| v.to_bits()));
        };
        collect(session.push_source(&source, 1.).unwrap());
        collect(session.end_track(1.).unwrap());
        if empty {
            session
                .begin_reference_track_filtered(1, Some(0.), None, -18., None)
                .unwrap();
            collect(session.end_track(1.).unwrap());
        }
        collect(session.finish(1.).unwrap());
        assert_eq!(session.output_format().sample_rate(), rate);
        assert_eq!(session.output_format().layout(), layout);
        assert_eq!(session.input_format().sample_rate(), source_rate);
        assert_eq!(
            pcm.len() / width,
            (99_usize * rate as usize).div_ceil(source_rate as usize)
        );
        (pcm, tails)
    };
    for mask in [0x3, 0x3f, 0x63f] {
        for (source_rate, rate) in [
            (44100, 44100),
            (48000, 48000),
            (48000, 44100),
            (48000, 96000),
            (192000, 192000),
            (384000, 384000),
        ] {
            let original = render(mask, source_rate, rate, false);
            assert!(original.1 > 0);
            assert_eq!(
                render(mask, source_rate, rate, true),
                original,
                "an empty successor changed the previous source filter at {source_rate} → {rate} Hz/{mask:#x}"
            );
        }
    }
}
#[test]
fn disabled_independent_eq_does_not_prevent_native_speaker_playback() {
    let mut effects = Profile::default();
    effects.equalizer.bands[0] =
        crate::dsp::equalizer::Band::new(crate::dsp::equalizer::FilterKind::Bell, 1000., 6., 1.)
            .unwrap();
    let mut right = effects.equalizer.clone();
    right.enabled = true;
    right.bands[0].gain_db = -6.;
    effects.equalizer.channels_linked = false;
    effects.equalizer.right = Some(Box::new(right));
    effects.equalizer.enabled = false;
    effects.equalizer_compensation = true;
    let mut wide =
        super::super::FramePostProcessor::with_channels(48000, 8, effects.clone(), 1.).unwrap();
    wide.push([0.125; 8], 1.).unwrap();
    assert_eq!(wide.pop().unwrap(), [0.125; 8]);
    effects.equalizer.enabled = true;
    assert!(super::super::FramePostProcessor::with_channels(48000, 2, effects.clone(), 1.).is_ok());
    assert!(wide.transition_to(effects).is_err());
    wide.push([0.25; 8], 1.).unwrap();
    assert_eq!(wide.pop().unwrap(), [0.25; 8]);
}
#[test]
fn eight_channel_output_keeps_speakers_and_drains_once() {
    let layout = crate::dsp::ChannelLayout::Mask(0x63f);
    let format = PcmFormat::with_layout(48000, layout).unwrap();
    let mut profile = PlaybackProfile::neutral();
    let mut pre = crate::dsp::multichannel::Profile::identity(layout).unwrap();
    pre.enabled = true;
    pre.channels[7].delay_ms = 1.;
    profile.pre_downmix = Some(std::sync::Arc::new(pre));
    let mut session =
        PlaybackSession::with_output_layout(format, 48000, layout, profile, 1.).unwrap();
    session
        .begin_track(
            0,
            SourceGain::Unprocessed {
                gain_db: 0.,
                peak: None,
            },
        )
        .unwrap();
    let mut input = vec![0.; 8 * 100];
    for (ch, sample) in input.iter_mut().take(8).enumerate() {
        *sample = (ch + 1) as f64 / 100.;
    }
    let mut output = session.push_source(&input, 1.).unwrap().samples.to_vec();
    output.extend(session.end_track(1.).unwrap().samples);
    let final_block = session.finish(1.).unwrap();
    let tail = final_block.tail_samples.len() / 8;
    output.extend(final_block.samples);
    assert_eq!(output.len() / 8 - tail, 100);
    for ch in 0..7 {
        assert_eq!(output[ch], input[ch]);
    }
    assert_eq!(output[7], 0.);
    assert_eq!(output[48 * 8 + 7], input[7]);
    assert!(session.finish(1.).unwrap().samples.is_empty());
    assert_eq!(session.output_format(), format);
}
#[test]
fn eight_channel_resampling_preserves_split_visits_and_final_source_gain() {
    let render = |cuts: &[usize], empty: bool, rate| {
        let layout = crate::dsp::ChannelLayout::Mask(0x63f);
        let mut profile = PlaybackProfile::neutral();
        profile.effects.ceiling_db = Some(-1.);
        profile.effects.impulse = Some(std::sync::Arc::new(
            Impulse::new(48000, 1, &[0.5, 0.25, 0.125]).unwrap(),
        ));
        let mut pre = crate::dsp::multichannel::Profile::identity(layout).unwrap();
        pre.enabled = true;
        pre.channels[7].delay_ms = 0.125;
        profile.pre_downmix = Some(std::sync::Arc::new(pre));
        let mut session = PlaybackSession::with_output_layout(
            PcmFormat::with_layout(48000, layout).unwrap(),
            rate,
            layout,
            profile,
            1.,
        )
        .unwrap();
        let source: Vec<_> = (0..257 * 8)
            .map(|i| {
                if i / 8 == 256 {
                    (i % 8 + 1) as f64 / 100.
                } else {
                    0.
                }
            })
            .collect();
        let mut pcm = Vec::new();
        let mut tails = 0;
        let mut completed = Vec::new();
        let mut at = 0;
        let mut collect = |block: PlaybackBlock<'_>| {
            pcm.extend_from_slice(block.samples);
            tails += block.tail_samples.len() / 8;
            completed.extend(block.spans.iter().filter(|s| s.complete).map(|s| s.token));
        };
        for (token, &end) in cuts.iter().enumerate() {
            session
                .begin_track(
                    token,
                    SourceGain::Unprocessed {
                        gain_db: -3.,
                        peak: Some(0.1),
                    },
                )
                .unwrap();
            collect(session.push_source(&source[at * 8..end * 8], 1.).unwrap());
            collect(session.end_track(1.).unwrap());
            at = end;
        }
        if empty {
            session
                .begin_track(
                    cuts.len(),
                    SourceGain::Unprocessed {
                        gain_db: -12.,
                        peak: None,
                    },
                )
                .unwrap();
            collect(session.end_track(1.).unwrap());
        }
        collect(session.finish(1.).unwrap());
        assert!(session.finish(1.).unwrap().samples.is_empty());
        assert_eq!(
            pcm.len() / 8 - tails,
            (257_usize * rate as usize).div_ceil(48000)
        );
        assert_eq!(
            completed,
            (0..cuts.len() + usize::from(empty)).collect::<Vec<_>>()
        );
        assert_eq!(session.diagnostics().output_channels, 8);
        (pcm, tails)
    };
    for rate in [48000, 44100, 96000] {
        let original = render(&[257], false, rate);
        assert_eq!(original, render(&[17, 31, 257], false, rate));
        assert_eq!(original, render(&[17, 31, 257], true, rate));
    }
}
#[test]
fn one_session_preserves_natural_join_samples_and_separates_tail_from_source_time() {
    let source: Vec<f64> = (0..2002).map(|n| 0.1 * (n as f64 * 0.13).sin()).collect();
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
                gain_db: 20. * 0.5_f64.log10(),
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
    let local = render(false);
    let remote = render(true);
    assert_eq!(local.len(), remote.len());
    for (local, remote) in local.iter().zip(remote) {
        assert!((local - remote).abs() < 1e-15);
    }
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
fn boosted_tone_and_preamp_reach_the_selected_output_limiter() {
    let format = PcmFormat::new(48000, 2).unwrap();
    let mut profile = PlaybackProfile::neutral();
    profile.bass = 6.;
    profile.preamp = 6.;
    profile.effects.ceiling_db = Some(-1.);
    let mut session = PlaybackSession::new(format, 48000, profile, 1.).unwrap();
    session
        .begin_track(0, SourceGain::AlreadyApplied { peak: None })
        .unwrap();
    let input = (0..4800)
        .flat_map(|i| {
            let phase = std::f64::consts::TAU * f64::from(i) / 1200.;
            let sample = 0.75 * phase.sin();
            [sample, sample]
        })
        .collect::<Vec<_>>();
    let mut output = session.push_source(&input, 1.).unwrap().samples.to_vec();
    output.extend(session.end_track(1.).unwrap().samples);
    output.extend(session.finish(1.).unwrap().samples);
    assert_eq!(output.len(), input.len());
    let d = session.diagnostics();
    assert!(
        d.input_peak[0] > 1.5,
        "tone gain was cancelled before protection"
    );
    assert!(d.limiter.unwrap().maximum_reduction_db > 4.);
    assert!(d.output_peak[0] <= 10_f64.powf(-1. / 20.));
    assert_eq!(d.guarded_samples, 0);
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
    assert!((d.input_peak[0] - 0.25 * 0.5 * 10_f64.powf(-6. / 20.)).abs() < 1e-7);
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

#[test]
fn source_channel_delays_keep_original_occurrences_and_exclude_their_final_tail() {
    use crate::dsp::{ChannelLayout, multichannel};
    let layout = ChannelLayout::from_mask(0x3f).unwrap();
    let run = |cuts: &[usize], rate| {
        let mut pre = multichannel::Profile::identity(layout).unwrap();
        pre.enabled = true;
        pre.channels[0].delay_ms = 1.;
        let mut profile = PlaybackProfile::neutral();
        profile.pre_downmix = Some(std::sync::Arc::new(pre));
        let mut session = PlaybackSession::new(
            PcmFormat::with_layout(48000, layout).unwrap(),
            rate,
            profile,
            1.,
        )
        .unwrap();
        let source: Vec<_> = (0..600)
            .map(|i| if i % 6 == 0 { 0.2 } else { 0. })
            .collect();
        let mut pcm = Vec::new();
        let mut completed = Vec::new();
        let mut tails = 0;
        let mut at = 0;
        let mut collect = |b: PlaybackBlock<'_>| {
            pcm.extend_from_slice(b.samples);
            tails += b.tail_samples.len() / 2;
            completed.extend(b.spans.iter().filter(|s| s.complete).map(|s| s.token));
        };
        for (token, &end) in cuts.iter().enumerate() {
            session
                .begin_track(
                    token,
                    SourceGain::Unprocessed {
                        gain_db: 0.,
                        peak: Some(0.2),
                    },
                )
                .unwrap();
            collect(session.push_source(&source[at * 6..end * 6], 1.).unwrap());
            collect(session.end_track(1.).unwrap());
            at = end;
        }
        collect(session.finish(1.).unwrap());
        assert!(session.finish(1.).unwrap().samples.is_empty());
        assert_eq!(
            pcm.len() / 2 - tails,
            (100_u64 * u64::from(rate)).div_ceil(48000) as usize
        );
        (pcm, completed, tails)
    };
    for rate in [48000, 44100] {
        let a = run(&[100], rate);
        let b = run(&[21, 59, 100], rate);
        assert_eq!(a.0, b.0);
        assert_eq!(b.1, vec![0, 1, 2]);
        assert!(a.2 > 0);
    }
}

#[test]
fn source_channel_empty_submissions_require_an_active_source_visit() {
    for enabled in [false, true] {
        let mut profile = PlaybackProfile::neutral();
        let mut pre =
            crate::dsp::multichannel::Profile::identity(crate::dsp::ChannelLayout::STEREO).unwrap();
        pre.enabled = enabled;
        profile.pre_downmix = Some(std::sync::Arc::new(pre));
        let mut session =
            PlaybackSession::new(PcmFormat::new(48000, 2).unwrap(), 48000, profile, 1.).unwrap();
        assert!(session.push_source(&[], 1.).is_err());
        session
            .begin_track(
                0,
                SourceGain::Unprocessed {
                    gain_db: 0.,
                    peak: None,
                },
            )
            .unwrap();
        assert!(session.push_source(&[], 1.).unwrap().samples.is_empty());
        session.end_track(1.).unwrap();
        assert!(session.push_source(&[], 1.).is_err());
        assert!(session.finish(1.).unwrap().samples.is_empty());
    }
}

#[test]
fn trailing_empty_visits_do_not_change_multichannel_tail_gain() {
    let run = |empty: bool, rate, protection: bool| {
        let layout = crate::dsp::ChannelLayout::Mask(0x3f);
        let mut pre = crate::dsp::multichannel::Profile::identity(layout).unwrap();
        pre.enabled = true;
        pre.channels[0].impulse = Some(std::sync::Arc::new(
            Impulse::new(48000, 1, &[0.5, 0.25, 0.125]).unwrap(),
        ));
        let mut profile = PlaybackProfile::neutral();
        profile.pre_downmix = Some(std::sync::Arc::new(pre));
        if protection {
            profile.effects.ceiling_db = Some(-1.);
            profile.effects.equalizer.enabled = true;
            profile.effects.equalizer.band_count = 1;
            profile.effects.equalizer.bands[0] = crate::dsp::equalizer::Band::new(
                crate::dsp::equalizer::FilterKind::Bell,
                1000.,
                6.,
                1.,
            )
            .unwrap();
        }
        let mut session = PlaybackSession::new(
            PcmFormat::with_layout(48000, layout).unwrap(),
            rate,
            profile,
            1.,
        )
        .unwrap();
        let mut source = vec![0.; 257 * 6];
        source[256 * 6] = 0.4;
        let mut output = Vec::new();
        let mut tail = 0;
        let mut collect = |b: PlaybackBlock<'_>| {
            tail += b.tail_samples.len() / 2;
            output.extend_from_slice(b.samples);
        };
        session
            .begin_track(
                0,
                SourceGain::Unprocessed {
                    gain_db: 0.,
                    peak: Some(0.4),
                },
            )
            .unwrap();
        collect(session.push_source(&source, 1.).unwrap());
        collect(session.end_track(1.).unwrap());
        if empty {
            session
                .begin_track(
                    1,
                    SourceGain::Unprocessed {
                        gain_db: -12.,
                        peak: None,
                    },
                )
                .unwrap();
            collect(session.end_track(1.).unwrap());
        }
        collect(session.finish(1.).unwrap());
        assert!(session.finish(1.).unwrap().samples.is_empty());
        (output, tail)
    };
    for rate in [48000, 44100] {
        for protection in [false, true] {
            let original = run(false, rate, protection);
            let empty = run(true, rate, protection);
            assert_eq!(original.1, empty.1);
            assert!(
                original.0 == empty.0,
                "empty visit changed the programme at {rate}, protection={protection}"
            );
        }
    }
}
