use super::*;

#[path = "network_audio_identity_test_support.rs"]
mod fixtures;
use fixtures::{Change, observe};

#[test]
fn upnp_delivery_preserves_native_multichannel_clock_and_wide_pcm_precision() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../aede-audio/tests/fixtures/format-parity");
    for (name, floating) in [("pcm32.wav", false), ("float64.wav", true)] {
        let observed = fixtures::observe_file(root.join(name));
        assert!(observed.accepted && !observed.catalog_changed);
        let chain = observed.chain.as_ref().unwrap();
        assert_eq!(chain["precision"], 64);
        assert_eq!(chain["scope"], "prepared_pcm");
        assert_eq!(chain["output"]["bits"], if floating { 53 } else { 32 });
        assert_eq!(chain["output"]["channels"], 6);
        assert_eq!(chain["output"]["rate"], 48_000);
        assert!(chain["bytesSent"].as_u64().unwrap() > 0);
        let output = observed.served.unwrap();
        let depth = if floating { 64 } else { 32 };
        assert_eq!(
            u32::from_le_bytes(output[24..28].try_into().unwrap()),
            48_000
        );
        assert_eq!(u16::from_le_bytes(output[22..24].try_into().unwrap()), 6);
        assert_eq!(
            u16::from_le_bytes(output[34..36].try_into().unwrap()),
            depth
        );
        assert_eq!(u32::from_le_bytes(output[40..44].try_into().unwrap()), 0x3f);
        assert_eq!(
            u32::from_le_bytes(output[44..48].try_into().unwrap()),
            if floating { 3 } else { 1 }
        );
        let payload = |bytes: &[u8]| bytes.windows(4).position(|part| part == b"data").unwrap() + 8;
        let input_at = payload(&observed.original);
        let output_at = payload(&output);
        let width = usize::from(depth / 8);
        assert_eq!(output.len() - output_at, 10_001 * 6 * width);
        for sample in 0..10_001 * 6 {
            let sample_at = sample * width;
            let word = |bytes: &[u8], at: usize| {
                if floating {
                    f64::from_le_bytes(bytes[at..at + 8].try_into().unwrap())
                } else {
                    f64::from(i32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()))
                        / 2147483648.
                }
            };
            let expected = word(&observed.original, input_at + sample_at);
            let actual = word(&output, output_at + sample_at);
            assert_eq!(actual, expected, "{name} sample {sample}");
        }
    }
}

#[test]
fn unchanged_catalog_original_is_transferred_after_network_acceptance() {
    let observed = observe(Change::None);
    assert!(observed.accepted);
    assert!(!observed.catalog_changed);
    assert_eq!(
        observed.served.as_deref(),
        Some(observed.original.as_slice())
    );
}

#[test]
fn changed_catalog_original_is_refused_before_network_acceptance() {
    let observed = observe(Change::BeforeAdmission);
    assert!(!observed.accepted);
    assert!(observed.catalog_changed);
    assert!(observed.served.is_none());
    assert!(observed.chain.is_none());
    assert_eq!(observed.status, None);
}

#[test]
fn changed_catalog_original_after_acceptance_is_refused_before_transfer() {
    let observed = observe(Change::AfterAdmission);
    assert!(observed.accepted);
    assert!(observed.catalog_changed);
    assert!(
        observed.served.is_none(),
        "changed original reached the renderer: {} replacement bytes served",
        observed.served.as_ref().map_or(0, Vec::len),
    );
    assert_eq!(observed.status, Some("failed"));
}

#[test]
fn network_api_renders_the_requested_dsp_profile_before_upnp_delivery() {
    let observed = fixtures::observe_with_processing(Change::None, true);
    assert!(observed.accepted);
    assert!(!observed.catalog_changed);
    let bytes = observed.served.unwrap();
    assert_eq!(&bytes[..4], b"RIFF");
    assert_eq!(u16::from_le_bytes(bytes[34..36].try_into().unwrap()), 24);
    assert_eq!(u16::from_le_bytes(bytes[22..24].try_into().unwrap()), 2);
    let original =
        i16::from_le_bytes(observed.original[244..246].try_into().unwrap()) as f64 / 32768.;
    let at = 44 + 100 * 6;
    let sample =
        i32::from_le_bytes([0, bytes[at], bytes[at + 1], bytes[at + 2]]) as f64 / 2147483648.;
    assert!((sample - original * 10f64.powf(-6. / 20.)).abs() < 2e-7);
}

#[test]
fn network_dsd_observation_matches_the_float64_multichannel_wav_received() {
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../aede-audio/tests/fixtures/dst/surround6-64.dff");
    let observed = fixtures::observe_file(source);
    assert!(observed.accepted && !observed.catalog_changed);
    let bytes = observed.served.unwrap();
    let chain = observed.chain.unwrap();
    assert_eq!(chain["source"]["codec"], "dsd");
    assert_eq!(chain["source"]["bits"], 1);
    assert_eq!(chain["input"]["bits"], serde_json::Value::Null);
    assert_eq!(chain["output"]["bits"], 53);
    assert_eq!(chain["output"]["storageBits"], 64);
    assert_eq!(u16::from_le_bytes(bytes[34..36].try_into().unwrap()), 64);
    assert_eq!(u16::from_le_bytes(bytes[22..24].try_into().unwrap()), 6);
    assert_eq!(
        chain["output"]["rate"],
        u32::from_le_bytes(bytes[24..28].try_into().unwrap())
    );
    assert_eq!(u32::from_le_bytes(bytes[40..44].try_into().unwrap()), 0x60f);
    assert_eq!(u32::from_le_bytes(bytes[44..48].try_into().unwrap()), 3);
    let payload = bytes.windows(4).position(|part| part == b"data").unwrap() + 8;
    assert_eq!(chain["renderedFrames"], (bytes.len() - payload) / (6 * 8));
}
