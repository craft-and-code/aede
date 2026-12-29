use super::{FlacMd5Status, IntegerFileDecoder};
use std::path::PathBuf;
fn fixture(channels: usize, extension: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!(
        "tests/fixtures/integer32/pcm32-{channels}ch.{extension}"
    ))
}
fn reference(channels: usize) -> Vec<i32> {
    let pattern = [
        i32::MIN,
        i32::MAX,
        16_777_217,
        -16_777_217,
        1,
        -1,
        0,
        16_777_215,
    ];
    (0..4233)
        .flat_map(|frame| (0..channels).map(move |channel| pattern[(frame + channel * 3) % 8]))
        .collect()
}
#[test]
fn native_32_bit_flac_and_wave_preserve_low_bits_endpoints_order_and_eof() {
    for channels in [1, 2] {
        let expected = reference(channels);
        for extension in ["wav", "flac"] {
            for block in [1, 127, 4096] {
                let mut decoder = IntegerFileDecoder::open(&fixture(channels, extension)).unwrap();
                assert_eq!(decoder.format().sample_rate(), 96_000);
                assert_eq!(decoder.format().bits_per_sample(), 32);
                assert_eq!(usize::from(decoder.format().channels()), channels);
                let mut actual = Vec::new();
                let mut buffer = vec![123; block * channels];
                loop {
                    let n = decoder.read_frames(&mut buffer).unwrap();
                    if n == 0 {
                        break;
                    }
                    actual.extend_from_slice(&buffer[..n * channels]);
                }
                assert_eq!(actual, expected, "{channels} {extension} {block}");
                assert_eq!(decoder.read_frames(&mut buffer).unwrap(), 0);
                assert_eq!(
                    decoder.flac_md5_status(),
                    if extension == "flac" {
                        Some(FlacMd5Status::Verified)
                    } else {
                        None
                    }
                );
            }
        }
    }
}
#[test]
fn an_integer_seek_observes_cancellation_at_decoded_eof() {
    for extension in ["wav", "flac"] {
        let mut decoder = IntegerFileDecoder::open(&fixture(2, extension)).unwrap();
        let total = decoder.total_frames().unwrap();
        assert_eq!(decoder.skip_frames(total, || false).unwrap().frames, total);
        let mut polls = 0;
        assert!(
            matches!(
                decoder.skip_frames(1, || {
                    polls += 1;
                    polls >= 2
                }),
                Err(super::Error::SeekCancelled)
            ),
            "{extension}"
        );
    }
}

#[test]
fn original_32_bit_seeks_keep_the_exact_suffix_and_complete_flac_signature() {
    for extension in ["wav", "flac"] {
        let mut decoder = IntegerFileDecoder::open(&fixture(2, extension)).unwrap();
        assert_eq!(decoder.skip_frames(4095, || false).unwrap().frames, 4095);
        let mut actual = Vec::new();
        let mut buffer = [0; 254];
        loop {
            let n = decoder.read_frames(&mut buffer).unwrap();
            if n == 0 {
                break;
            }
            actual.extend_from_slice(&buffer[..n * 2]);
        }
        assert_eq!(actual, reference(2)[4095 * 2..]);
        if extension == "flac" {
            assert_eq!(decoder.flac_md5_status(), Some(FlacMd5Status::Verified));
        }
    }
}
