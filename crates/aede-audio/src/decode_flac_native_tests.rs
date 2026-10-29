use super::*;
use symphonia::core::{formats::FormatOptions, probe::Hint};

#[test]
fn reference_flac_packets_must_contain_exactly_one_complete_frame() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/format-parity/stereo-flac.mka");
    let original = std::fs::read(&path).unwrap();
    let mut probed = crate::decode::probe_file(
        std::fs::File::open(&path).unwrap(),
        &Hint::new(),
        &FormatOptions {
            enable_gapless: true,
            ..Default::default()
        },
    )
    .unwrap();
    let first = probed.format.next_packet().unwrap();
    let second = probed.format.next_packet().unwrap();
    let mut control =
        crate::decode::make_decoder(&probed.params, &DecoderOptions::default()).unwrap();
    assert!(control.decode(&first).unwrap().frames() > 0);
    assert!(control.decode(&second).unwrap().frames() > 0);
    for suffix in [&[0u8][..], second.data.as_ref()] {
        let mut data = first.data.to_vec();
        data.extend(suffix);
        let combined = Packet::new_from_boxed_slice(
            first.track_id(),
            first.ts(),
            first.dur(),
            data.into_boxed_slice(),
        );
        let mut decoder =
            crate::decode::make_decoder(&probed.params, &DecoderOptions::default()).unwrap();
        assert!(decoder.decode(&combined).is_err());
        assert_eq!(decoder.last_decoded().frames(), 0);
        decoder.reset();
        assert!(decoder.decode(&first).is_err());
        assert_eq!(decoder.finalize().verify_ok, Some(false));
    }
    assert_eq!(std::fs::read(path).unwrap(), original);
}
