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
