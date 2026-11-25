use super::*;

#[test]
fn live_ready_neutral_legacy_outputs_keep_one_volume_owner_and_exact_frame_counts() {
    let profile = PlaybackProfile::default();
    assert!(!profile.requires_post());
    for channels in [2, 8] {
        let mut post =
            FramePostProcessor::for_live_profile(48000, channels, &profile, 0.5).unwrap();
        let mut input = [0.; 8];
        input[..channels].fill(0.25);
        let mut expected = [0.; 8];
        expected[..channels].fill(0.125);
        for _ in 0..37 {
            post.push(input, 0.5).unwrap();
            assert_eq!(post.pop(), Some(expected));
        }
        assert_eq!(post.finish().unwrap(), 0);
        assert!(post.pop().is_none());
        assert_eq!(post.diagnostics().input_frames, 37);
    }
}

#[test]
fn refused_wide_pcm_cannot_leak_partial_channels_or_advance_volume() {
    for channels in [8, 6, 3, 2] {
        for bad in [f64::NAN, f64::INFINITY, 2e12] {
            let mut post =
                FramePostProcessor::with_channels(48000, channels, Profile::default(), 1.).unwrap();
            let mut invalid = [0.25; 8];
            invalid[channels - 1] = bad;
            assert!(post.push(invalid, 0.25).is_err());
            let mut valid = [0.; 8];
            valid[..channels].fill(0.125);
            post.push(valid, 1.).unwrap();
            assert_eq!(
                post.pop().unwrap(),
                valid,
                "rejected PCM must not leave a partial channel frame or volume ramp"
            );
            assert_eq!(post.finish().unwrap(), 0);
            assert!(post.pop().is_none());
        }
    }
}
