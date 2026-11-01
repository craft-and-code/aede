use super::*;
#[test]
fn routing_polarity_and_delay_keep_every_channel_and_tail_across_block_splits() {
    let layout = ChannelLayout::from_mask(0x3f).unwrap();
    let mut profile = Profile::identity(layout).unwrap();
    profile.enabled = true;
    profile.matrix.swap(0, 5);
    profile.channels[0].inverted = true;
    profile.channels[1].delay_ms = 1.;
    let render = |block: usize| {
        let mut p = Processor::new(48000, layout, profile.clone()).unwrap();
        let mut source = vec![0.; 6 * 63];
        source[..6].copy_from_slice(&[0.1, 0.2, 0.3, 0.4, 0.5, 0.6]);
        let mut output = Vec::new();
        for chunk in source.chunks(6 * block) {
            output.extend_from_slice(p.push(chunk).unwrap());
        }
        output.extend_from_slice(p.finish().unwrap());
        assert_eq!(p.tail_frames(), 48);
        assert!(p.finish().unwrap().is_empty());
        output
    };
    let output = render(7);
    assert_eq!(output, render(63));
    assert_eq!(output[0], -0.6);
    assert_eq!(output[1], 0.);
    assert_eq!(output[6 * 48 + 1], 0.2);
    assert_eq!(output[5], 0.1);
}

#[test]
fn independent_mono_fir_preserves_other_channels_alignment_and_original_final_impulse() {
    use std::sync::Arc;
    let layout = crate::ChannelLayout::Mask(0x3f);
    let run = |block: usize| {
        let mut profile = super::Profile::identity(layout).unwrap();
        profile.enabled = true;
        profile.channels[0].impulse = Some(Arc::new(
            crate::effects::Impulse::new(48000, 1, &[0.5, 0.25, 0.125]).unwrap(),
        ));
        let mut processor = super::Processor::new(48000, layout, profile).unwrap();
        let mut input = vec![0.; 257 * 6];
        input[256 * 6] = 0.4;
        input[256 * 6 + 1] = 0.2;
        let mut output = Vec::new();
        for part in input.chunks(block * 6) {
            output.extend_from_slice(processor.push(part).unwrap());
        }
        output.extend_from_slice(processor.finish().unwrap());
        output
    };
    let output = run(7);
    assert_eq!(output, run(257));
    assert_eq!(output.len(), 259 * 6);
    for i in 0..259 {
        let expected = if i == 256 {
            0.2
        } else if i == 257 {
            0.1
        } else if i == 258 {
            0.05
        } else {
            0.
        };
        assert!((output[i * 6] - expected).abs() < 1e-6);
        assert!((output[i * 6 + 1] - if i == 256 { 0.2 } else { 0. }).abs() < 1e-6);
    }
}
