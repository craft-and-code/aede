use super::*;

#[test]
fn refused_successor_keeps_the_previous_sources_pending_samples_and_completion() {
    fn render<const N: usize>(refused: Option<(u32, f64, bool)>) -> (Vec<[u64; N]>, Vec<usize>) {
        let mut source = ChannelSourceProcessor::<N>::new(48000);
        let mut parts = source.begin(7, 44100, ToneControls::FLAT, 0.).unwrap();
        parts.extend(source.push(&[[0.125 + 2_f64.powi(-45); N]; 97]).unwrap());
        parts.extend(source.end().unwrap());
        if let Some((rate, gain, disabled_filter)) = refused {
            let filter = disabled_filter.then(|| {
                crate::dsp::multichannel::Profile::identity(if N == 2 {
                    crate::dsp::ChannelLayout::STEREO
                } else {
                    crate::dsp::ChannelLayout::Mask(0x63f)
                })
                .unwrap()
            });
            assert!(
                source
                    .begin_output_filtered(8, rate, ToneControls::FLAT, gain, true, filter)
                    .is_err()
            );
        }
        parts.extend(source.finish().unwrap());
        let completed = parts
            .iter()
            .filter(|p| p.complete)
            .map(|p| p.token)
            .collect();
        let words = parts
            .into_iter()
            .flat_map(|p| p.frames)
            .map(|f| f.map(f64::to_bits))
            .collect();
        (words, completed)
    }
    fn check<const N: usize>() {
        let reference = render::<N>(None);
        assert_eq!(reference.0.len(), (97_usize * 48000).div_ceil(44100));
        assert_eq!(reference.1, [7]);
        for attempt in [
            (48000, f64::NAN, false),
            (768000, 0., false),
            (48000, 0., true),
        ] {
            assert_eq!(render::<N>(Some(attempt)), reference);
        }
    }
    check::<2>();
    check::<8>();
}

#[test]
fn refused_gain_cannot_replace_the_filter_history_of_a_compatible_source() {
    let make_filter = |gain| {
        let mut profile =
            crate::dsp::multichannel::Profile::identity(crate::dsp::ChannelLayout::STEREO).unwrap();
        profile.enabled = true;
        for channel in &mut profile.channels {
            channel.equalizer.enabled = true;
            channel.equalizer.bands[0].gain_db = gain;
        }
        profile
    };
    let filter = make_filter(3.);
    let frames: Vec<_> = (0..4096)
        .map(|n| [0.1 * (n as f64 * 0.037).sin(); 2])
        .collect();
    let render = |refused| {
        let mut source = SourceProcessor::new(48000);
        let mut parts = source
            .begin_output_filtered(0, 48000, ToneControls::FLAT, 0., true, Some(filter.clone()))
            .unwrap();
        parts.extend(source.push(&frames[..2048]).unwrap());
        parts.extend(source.end().unwrap());
        if refused {
            assert!(
                source
                    .begin_output_filtered(
                        1,
                        48000,
                        ToneControls::FLAT,
                        f64::NAN,
                        true,
                        Some(make_filter(-3.))
                    )
                    .is_err()
            );
        }
        parts.extend(
            source
                .begin_output_filtered(1, 48000, ToneControls::FLAT, 0., true, Some(filter.clone()))
                .unwrap(),
        );
        parts.extend(source.push(&frames[2048..]).unwrap());
        parts.extend(source.end().unwrap());
        parts.extend(source.finish().unwrap());
        parts
            .into_iter()
            .flat_map(|p| p.frames)
            .map(|f| f.map(f64::to_bits))
            .collect::<Vec<_>>()
    };
    let expected = render(false);
    let actual = render(true);
    assert_eq!(actual.len(), expected.len());
    assert!(
        actual == expected,
        "refused gain changed the compatible source filter history"
    );
}

#[test]
fn compatible_tracks_keep_one_converter_and_tone_history_with_exact_attribution() {
    let source: Vec<_> = (0..20002)
        .map(|i| [0.2 * (i as f64 * 0.17).sin(), 0.2 * (i as f64 * 0.31).cos()])
        .collect();
    let run = |cuts: &[usize]| {
        let mut p = SourceProcessor::new(48000);
        let mut all = Vec::new();
        let mut ended = Vec::new();
        let mut counts = vec![0; cuts.len()];
        let mut start = 0;
        for (token, &end) in cuts.iter().enumerate() {
            let mut chunks = p
                .begin(token, 44100, ToneControls::new(6., -3.).unwrap(), -6.)
                .unwrap();
            for block in source[start..end].chunks(197) {
                chunks.extend(p.push(block).unwrap());
            }
            chunks.extend(p.end().unwrap());
            for chunk in chunks {
                counts[chunk.token] += chunk.frames.len();
                all.extend(chunk.frames);
                if chunk.complete {
                    ended.push(chunk.token);
                }
            }
            start = end;
        }
        for chunk in p.finish().unwrap() {
            counts[chunk.token] += chunk.frames.len();
            all.extend(chunk.frames);
            if chunk.complete {
                ended.push(chunk.token);
            }
        }
        (
            all.into_iter()
                .map(|f| f.map(f64::to_bits))
                .collect::<Vec<_>>(),
            counts,
            ended,
        )
    };
    let (whole, _, _) = run(&[source.len()]);
    let (split, counts, ended) = run(&[10001, source.len()]);
    assert_eq!(split, whole);
    assert_eq!(split.len(), (source.len() * 48000).div_ceil(44100));
    assert_eq!(counts.iter().sum::<usize>(), split.len());
    assert_eq!(ended, vec![0, 1]);
}

#[test]
fn short_visits_retain_fractional_frames_and_unique_repeat_tokens() {
    for (input, output) in [
        (48000, 44100),
        (44100, 48000),
        (352800, 48000),
        (8000, 192000),
    ] {
        let source = vec![[0.125, -0.125]; 127];
        let render = |split: bool| {
            let mut processor = SourceProcessor::new(output);
            let mut parts = Vec::new();
            let chunk = if split { 1 } else { source.len() };
            for (token, frames) in source.chunks(chunk).enumerate() {
                parts.extend(
                    processor
                        .begin(token + 100, input, ToneControls::FLAT, 0.)
                        .unwrap(),
                );
                parts.extend(processor.push(frames).unwrap());
                parts.extend(processor.end().unwrap());
            }
            parts.extend(processor.finish().unwrap());
            let completions: Vec<_> = parts
                .iter()
                .filter(|p| p.complete)
                .map(|p| p.token)
                .collect();
            assert_eq!(
                completions,
                (100..100 + source.chunks(chunk).len()).collect::<Vec<_>>()
            );
            parts
                .into_iter()
                .flat_map(|p| p.frames)
                .map(|f| f.map(f64::to_bits))
                .collect::<Vec<_>>()
        };
        let whole = render(false);
        assert_eq!(render(true), whole);
        assert_eq!(
            whole.len(),
            (source.len() * output as usize).div_ceil(input as usize)
        );
    }
}
#[test]
fn changing_clock_or_tone_flushes_old_tail_once_and_keeps_each_visits_gain() {
    let mut p = SourceProcessor::new(48000);
    let mut parts = p.begin(1, 44100, ToneControls::FLAT, -6.).unwrap();
    parts.extend(p.push(&[[0.125, 0.125]; 441]).unwrap());
    parts.extend(p.end().unwrap());
    parts.extend(
        p.begin(2, 48000, ToneControls::new(3., 0.).unwrap(), -3.)
            .unwrap(),
    );
    parts.extend(p.push(&[[0.125, 0.125]; 480]).unwrap());
    parts.extend(p.end().unwrap());
    parts.extend(p.finish().unwrap());
    assert!(p.finish().unwrap().is_empty());
    assert_eq!(
        parts
            .iter()
            .filter(|p| p.complete)
            .map(|p| p.token)
            .collect::<Vec<_>>(),
        vec![1, 2]
    );
    for token in [1, 2] {
        let frames: Vec<_> = parts
            .iter()
            .filter(|p| p.token == token)
            .flat_map(|p| p.frames.iter())
            .collect();
        assert_eq!(frames.len(), 480);
        if token == 1 {
            assert!((frames[240][0] - 0.125 * 10_f64.powf(-6. / 20.)).abs() < 0.00001);
        }
    }
}

#[test]
fn a_short_pair_can_flush_before_admitting_a_third_visit_without_losing_frames() {
    let mut p = SourceProcessor::new(48000);
    let mut parts = Vec::new();
    for token in 0..2 {
        parts.extend(p.begin(token, 44100, ToneControls::FLAT, 0.).unwrap());
        parts.extend(p.push(&[[0.125, -0.125]]).unwrap());
        parts.extend(p.end().unwrap());
    }
    assert!(!parts.iter().any(|p| p.complete));
    parts.extend(p.finish().unwrap());
    assert_eq!(
        parts
            .iter()
            .filter(|p| p.complete)
            .map(|p| p.token)
            .collect::<Vec<_>>(),
        vec![0, 1]
    );
    assert_eq!(parts.iter().map(|p| p.frames.len()).sum::<usize>(), 3);
    p.begin(2, 44100, ToneControls::FLAT, 0.).unwrap();
    p.push(&[[0.125, -0.125]]).unwrap();
    p.end().unwrap();
    let tail = p.finish().unwrap();
    assert_eq!(tail.iter().map(|p| p.frames.len()).sum::<usize>(), 2);
    assert_eq!(
        tail.iter()
            .filter(|p| p.complete)
            .map(|p| p.token)
            .collect::<Vec<_>>(),
        vec![2]
    );
}

#[test]
fn live_source_gain_preserves_frame_attribution_and_natural_completion_without_reopening() {
    let mut source = SourceProcessor::new(48000);
    source.begin(7, 48000, ToneControls::FLAT, 0.).unwrap();
    let first = source.push(&[[0.1; 2]; 100]).unwrap();
    assert_eq!(first.iter().map(|p| p.frames.len()).sum::<usize>(), 100);
    assert!(source.update_controls(7, ToneControls::FLAT, -6.).unwrap());
    let next = source.push(&[[0.1; 2]; 1000]).unwrap();
    let frames = next
        .iter()
        .flat_map(|p| p.frames.iter())
        .collect::<Vec<_>>();
    assert!(frames[0][0] < 0.1 && frames[0][0] > 0.09);
    assert!((frames.last().unwrap()[0] - 0.1 * 10_f64.powf(-6. / 20.)).abs() < 1e-6);
    assert!(next.iter().all(|part| part.token == 7));
    let mut end = source.end().unwrap();
    end.extend(source.finish().unwrap());
    assert_eq!(end.iter().filter(|p| p.complete).count(), 1);
    assert!(!source.update_controls(7, ToneControls::FLAT, 0.).unwrap());
}
