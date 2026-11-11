use super::*;
#[test]
fn delayed_converter_tracks_keep_live_shelves_and_finish_each_visit_once() {
    let mut session =
        PcmSession::new(PcmFormat::new(44100, 2).unwrap(), 48000, ToneControls::FLAT).unwrap();
    session.begin_track(1, 0.).unwrap();
    assert!(session.push_source(&[0.1; 2]).unwrap().samples.is_empty());
    session.end_track().unwrap();
    session.begin_track(2, 0.).unwrap();
    assert!(
        session
            .update_controls(2, ToneControls::new(-6., 0.).unwrap(), 0.)
            .unwrap()
    );
    let block = session.push_source(&vec![0.1; 16000]).unwrap();
    let mut samples = block.samples.to_vec();
    let mut completed = block
        .spans
        .iter()
        .filter(|s| s.complete)
        .map(|s| s.token)
        .collect::<Vec<_>>();
    let block = session.end_track().unwrap();
    samples.extend_from_slice(block.samples);
    completed.extend(block.spans.iter().filter(|s| s.complete).map(|s| s.token));
    let block = session.finish().unwrap();
    samples.extend_from_slice(block.samples);
    completed.extend(block.spans.iter().filter(|s| s.complete).map(|s| s.token));
    assert_eq!(completed, vec![1, 2]);
    assert_eq!(
        samples.len() / 2,
        (8001_u64 * 48000).div_ceil(44100) as usize
    );
    let mean = samples[samples.len() - 2000..samples.len() - 1800]
        .iter()
        .copied()
        .sum::<f32>()
        / 200.;
    assert!((mean - 0.1 * 10_f32.powf(-6. / 20.)).abs() < 1e-4, "{mean}");
    assert!(session.finish().unwrap().samples.is_empty());
    assert!(!session.update_controls(2, ToneControls::FLAT, 0.).unwrap());
}

#[test]
fn editing_before_first_converted_frame_ramps_from_the_captured_source_gain() {
    let mut session =
        PcmSession::new(PcmFormat::new(48000, 2).unwrap(), 48000, ToneControls::FLAT).unwrap();
    session.begin_track(1, -40.).unwrap();
    session
        .update_controls(1, ToneControls::FLAT, -34.)
        .unwrap();
    let first = session.push_source(&[0.1; 2]).unwrap();
    assert!(first.samples[0] < 0.002, "{}", first.samples[0]);
    assert!(first.samples[0] > 0.0009);
}

#[test]
fn changing_compensated_shelves_to_flat_crossfades_complete_profiles() {
    for bass in [-12., 12.] {
        let format = PcmFormat::new(48000, 2).unwrap();
        let tone = ToneControls::new(bass, 0.).unwrap();
        let mut session = PcmSession::unclipped(format, 48000, tone).unwrap();
        session.begin_track(1, -bass).unwrap();
        session.push_source(&vec![0.8; 48000 * 2]).unwrap();
        assert!(session.update_controls(1, ToneControls::FLAT, 0.).unwrap());
        let block = session.push_source(&vec![0.8; 480 * 2]).unwrap();
        assert!(
            block
                .samples
                .iter()
                .all(|sample| (*sample - 0.8).abs() < 0.0001),
            "bass {bass}: transition peak {}",
            block.samples.iter().copied().fold(0., f32::max)
        );
        assert!(
            block
                .samples
                .as_chunks::<2>()
                .0
                .iter()
                .all(|frame| frame[0] == frame[1])
        );
    }
}

#[test]
fn rapid_tone_updates_keep_the_gain_of_the_last_queued_profile_and_finish_once() {
    let format = PcmFormat::new(48000, 2).unwrap();
    let boost = ToneControls::new(12., 0.).unwrap();
    let mut session = PcmSession::unclipped(format, 48000, boost).unwrap();
    session.begin_track(7, -12.).unwrap();
    session.push_source(&vec![0.8; 48000 * 2]).unwrap();
    session.update_controls(7, ToneControls::FLAT, 0.).unwrap();
    let first = session.push_source(&vec![0.8; 120 * 2]).unwrap();
    assert!(first.samples.iter().all(|sample| *sample <= 0.8001));
    session
        .update_controls(7, ToneControls::new(-12., 0.).unwrap(), 0.)
        .unwrap();
    session.update_controls(7, boost, -12.).unwrap();
    let mut samples = Vec::new();
    for frames in [17, 103, 360, 1000, 2000] {
        samples.extend_from_slice(session.push_source(&vec![0.8; frames * 2]).unwrap().samples);
    }
    assert!(
        samples
            .iter()
            .all(|sample| sample.is_finite() && *sample < 0.85)
    );
    assert!(
        samples
            .as_chunks::<2>()
            .0
            .iter()
            .all(|frame| frame[0] == frame[1])
    );
    assert!((samples.last().unwrap() - 0.8).abs() < 0.0001);
    let block = session.end_track().unwrap();
    assert_eq!(block.spans.iter().filter(|span| span.complete).count(), 1);
    assert!(session.finish().unwrap().spans.is_empty());
}

#[test]
fn gain_edits_during_a_shelf_fade_do_not_release_an_older_profiles_headroom() {
    for queue_another_tone in [false, true] {
        let format = PcmFormat::new(48000, 2).unwrap();
        let mut session =
            PcmSession::unclipped(format, 48000, ToneControls::new(12., 0.).unwrap()).unwrap();
        session.begin_track(1, -12.).unwrap();
        session.push_source(&vec![0.8; 48000 * 2]).unwrap();
        session.update_controls(1, ToneControls::FLAT, 0.).unwrap();
        session.push_source(&vec![0.8; 120 * 2]).unwrap();
        let (tone, gain) = if queue_another_tone {
            let tone = ToneControls::new(6., 0.).unwrap();
            session.update_controls(1, tone, -6.).unwrap();
            (tone, -7.)
        } else {
            (ToneControls::FLAT, -1.)
        };
        session.update_controls(1, tone, gain).unwrap();
        let block = session.push_source(&vec![0.8; 4800 * 2]).unwrap();
        assert!(
            block
                .samples
                .iter()
                .all(|sample| sample.is_finite() && *sample < 0.85),
            "queued {queue_another_tone}, peak {}",
            block.samples.iter().copied().fold(0., f32::max),
        );
        assert!((block.samples.last().unwrap() - 0.8 * 10_f32.powf(-1. / 20.)).abs() < 0.0001);
    }
}

#[test]
fn a_new_tracks_gain_rebases_every_live_filter_branch_before_its_first_frame() {
    for (initial_bass, initial_gain, bass, gain, queued, gain_edit, next_gain, expected_peak) in [
        (0., 0., 6., -6., None, None, -30., 0.033),
        (12., -36., 0., -24., None, None, 0., 0.501),
        (12., -36., 0., -24., Some((6., -30.)), None, -6., 0.515),
        (0., 0., 6., -6., None, Some(-7.), -30., 0.036),
    ] {
        let format = PcmFormat::new(48000, 2).unwrap();
        let mut session =
            PcmSession::unclipped(format, 48000, ToneControls::new(initial_bass, 0.).unwrap())
                .unwrap();
        session.begin_track(1, initial_gain).unwrap();
        session.push_source(&vec![0.5; 48000 * 2]).unwrap();
        let mut tone = ToneControls::new(bass, 0.).unwrap();
        session.update_controls(1, tone, gain).unwrap();
        session.push_source(&vec![0.5; 100 * 2]).unwrap();
        if let Some((bass, gain)) = queued {
            tone = ToneControls::new(bass, 0.).unwrap();
            session.update_controls(1, tone, gain).unwrap();
        }
        if let Some(gain) = gain_edit {
            session.update_controls(1, tone, gain).unwrap();
            session.push_source(&vec![0.5; 50 * 2]).unwrap();
        }
        session.end_track().unwrap();
        session.begin_track(2, next_gain).unwrap();
        let block = session.push_source(&vec![0.5; 4800 * 2]).unwrap();
        assert!(
            block.samples.iter().all(|sample| *sample <= expected_peak),
            "gain {initial_gain} -> {next_gain}, queued {queued:?}, ramp {gain_edit:?}: peak {}",
            block.samples.iter().copied().fold(0., f32::max),
        );
        if initial_bass == 12. {
            assert!((block.samples[0] - 0.5).abs() < 0.001);
        }
        let expected = 0.5 * 10_f32.powf((tone.bass_db() + next_gain) / 20.);
        assert!((block.samples.last().unwrap() - expected).abs() < 0.0001);
        assert!(block.spans.iter().all(|span| span.token == 2));
    }
}

#[test]
fn a_pending_sources_edited_tone_keeps_its_own_level_when_the_converter_releases_it() {
    for change_previous_source_after_capture in [false, true] {
        let mut session =
            PcmSession::unclipped(PcmFormat::new(44100, 2).unwrap(), 48000, ToneControls::FLAT)
                .unwrap();
        session.begin_track(1, 0.).unwrap();
        assert!(session.push_source(&[0.5; 2]).unwrap().samples.is_empty());
        session.end_track().unwrap();
        session.begin_track(2, -30.).unwrap();
        session
            .update_controls(2, ToneControls::new(6., 0.).unwrap(), -36.)
            .unwrap();
        if change_previous_source_after_capture {
            session
                .update_controls(1, ToneControls::new(12., 0.).unwrap(), -12.)
                .unwrap();
        }
        let block = session.push_source(&vec![0.5; 12000 * 2]).unwrap();
        let samples = block
            .spans
            .iter()
            .filter(|span| span.token == 2)
            .flat_map(|span| block.samples[span.samples.clone()].iter().copied())
            .collect::<Vec<_>>();
        assert!(!samples.is_empty());
        assert!(samples[0] > 0.001);
        assert!(
            samples.iter().all(|sample| *sample <= 0.018),
            "peak {}",
            samples.iter().copied().fold(0., f32::max),
        );
        assert!((samples.last().unwrap() - 0.5 * 10_f32.powf(-30. / 20.)).abs() < 0.0001);
    }
}
