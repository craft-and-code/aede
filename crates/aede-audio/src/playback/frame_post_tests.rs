use super::*;

#[test]
fn refused_wide_pcm_cannot_leak_partial_channels_or_advance_volume() {
    for channels in [8, 6, 3, 2] {
        for bad in [f32::NAN, f32::INFINITY, 2e12] {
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
