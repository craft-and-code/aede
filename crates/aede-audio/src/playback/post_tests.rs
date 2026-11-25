use super::*;
#[test]
fn refused_pcm_budget_does_not_change_stereo_volume_or_frame_accounting() {
    let mut post = PostProcessor::new(48000, Profile::default(), 1.).unwrap();
    assert!(post.push([2e12, 0.], 0.25).is_err());
    post.push([0.125, -0.25], 1.).unwrap();
    assert_eq!(post.pop().unwrap(), [0.125, -0.25]);
    assert_eq!(post.finish().unwrap(), 0);
}
#[test]
fn post_mix_output_applies_volume_once_and_delivers_every_frame_after_lookahead() {
    let mut p = PostProcessor::new(
        48000,
        Profile {
            ceiling_db: Some(-1.),
            ..Profile::default()
        },
        0.5,
    )
    .unwrap();
    let mut output = Vec::new();
    for _ in 0..1000 {
        p.push([0.25, -0.25], 0.5).unwrap();
        while let Some(v) = p.pop() {
            output.push(v);
        }
    }
    assert_eq!(p.finish().unwrap(), 0);
    while let Some(v) = p.pop() {
        output.push(v);
    }
    assert_eq!(output, vec![[0.125, -0.125]; 1000]);
    assert_eq!(p.finish().unwrap(), 0);
}

#[test]
fn an_empty_programme_does_not_invent_an_impulse_tail_or_pending_history_frames() {
    let profile = Profile {
        impulse: Some(std::sync::Arc::new(
            crate::dsp::effects::Impulse::new(48000, 1, &[1., 0.5, 0.25]).unwrap(),
        )),
        ..Profile::default()
    };
    let mut processor = PostProcessor::new(48000, profile, 1.).unwrap();
    assert_eq!(processor.finish().unwrap(), 0);
    assert!(processor.pop().is_none());
}

#[test]
fn source_conversion_and_tone_then_post_mix_effects_are_continuous_across_natural_cuts() {
    use super::super::SourceProcessor as Processing;
    use crate::dsp::{ToneControls, effects::Impulse};
    let input: Vec<_> = (0..20002)
        .map(|n| [0.1 * (n as f64 * 0.17).sin(), 0.1 * (n as f64 * 0.31).cos()])
        .collect();
    let profile = Profile {
        ceiling_db: Some(-1.),
        crossfeed: 0.5,
        crossfeed_config: Default::default(),
        equalizer_compensation: false,
        impulse: Some(std::sync::Arc::new(
            Impulse::new(48000, 1, &[0.5, 0.25, 0.125]).unwrap(),
        )),
        equalizer: crate::dsp::equalizer::EqualizerProfile {
            enabled: true,
            band_count: 1,
            bands: vec![crate::dsp::equalizer::Band {
                gain_db: 6.,
                ..Default::default()
            }],
            ..Default::default()
        },
    };
    let render = |cuts: &[usize]| {
        let mut src = Processing::new(48000);
        let mut post = PostProcessor::new(48000, profile.clone(), 0.5).unwrap();
        let mut output = Vec::new();
        let mut start = 0;
        for (token, &end) in cuts.iter().enumerate() {
            let mut parts = src
                .begin_output(token, 44100, ToneControls::new(3., -2.).unwrap(), -6., true)
                .unwrap();
            for block in input[start..end].chunks(197) {
                parts.extend(src.push(block).unwrap());
            }
            parts.extend(src.end().unwrap());
            for frame in parts.into_iter().flat_map(|p| p.frames) {
                post.push(frame, 0.5).unwrap();
                while let Some(frame) = post.pop() {
                    output.push(frame);
                }
            }
            start = end;
        }
        for frame in src.finish().unwrap().into_iter().flat_map(|p| p.frames) {
            post.push(frame, 0.5).unwrap();
            while let Some(frame) = post.pop() {
                output.push(frame);
            }
        }
        assert_eq!(post.finish().unwrap(), 2);
        while let Some(frame) = post.pop() {
            output.push(frame);
        }
        output
    };
    let whole = render(&[input.len()]);
    assert_eq!(whole, render(&[10001, input.len()]));
    assert_eq!(whole.len(), (input.len() * 48000).div_ceil(44100) + 2);
}

#[test]
fn invalid_or_finalized_input_cannot_change_output_admission() {
    let mut post = PostProcessor::new(48000, Profile::default(), 1.).unwrap();
    assert!(post.push([f64::NAN, 0.], 1.).is_err());
    post.push([0.25, -0.25], 1.).unwrap();
    assert_eq!(post.pop(), Some([0.25, -0.25]));
    assert_eq!(post.finish().unwrap(), 0);
    assert!(post.push([0., 0.], 1.).is_err());
    assert_eq!(post.finish().unwrap(), 0);
    assert!(post.pop().is_none());
}

#[test]
fn source_observations_never_apply_gain_twice_and_a_mix_clears_only_attribution() {
    let mut profile = super::super::PlaybackProfile::neutral();
    profile.preamp = -6.;
    let controls = profile
        .prepare(
            48000,
            super::super::SourceGain::Unprocessed {
                gain_db: 0.,
                peak: Some(0.25),
            },
        )
        .unwrap();
    let mut post = PostProcessor::new(48000, profile.effects, 1.).unwrap();
    post.observe_source_controls(Some(controls)).unwrap();
    post.push([0.125, -0.125], 1.).unwrap();
    assert_eq!(post.pop(), Some([0.125, -0.125]));
    assert_eq!(post.diagnostics().source_gain_db, Some(-6.));
    post.observe_source_controls(None).unwrap();
    assert!(post.diagnostics().source_gain_db.is_none());
    assert_eq!(post.diagnostics().input_frames, 1);
    let mut invalid = controls;
    invalid.gain_db = f64::NAN;
    assert!(post.observe_source_controls(Some(invalid)).is_err());
    assert!(post.diagnostics().source_gain_db.is_none());
}
