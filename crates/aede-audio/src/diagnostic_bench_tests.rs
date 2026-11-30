use super::*;
fn settings() -> Settings {
    Settings {
        profile: PlaybackProfile::neutral(),
        volume: 1.,
        rate: None,
        layout: None,
        sample_format: SampleFormat::F64,
        quantization: QuantizationMode::PreserveExact,
        maximum_frames: 384_001,
    }
}
#[test]
fn full_software_benchmark_preserves_native_clocks_and_all_speakers_and_never_opens_output() {
    for (rate, mask) in [(44100, 3), (48000, 1), (96000, 0x3f), (192000, 0x63f)] {
        let format = PcmFormat::with_layout(rate, ChannelLayout::from_mask(mask).unwrap()).unwrap();
        let result = run_synthetic(format, &settings(), || Ok(())).unwrap();
        assert_eq!(result["input"]["rate"], rate);
        assert_eq!(result["output"]["rate"], rate);
        assert_eq!(result["output"]["mask"], mask);
        assert_eq!(result["inputFrames"], rate);
        assert_eq!(result["outputFrames"], rate);
        assert_eq!(result["output"]["sampleFormat"], "f64");
        assert_eq!(result["complete"], true);
        assert!(result["decodeMs"].as_f64().unwrap() >= 0.);
    }
}
#[test]
fn retired_synthetic_benchmark_cannot_create_or_decode_a_fixture() {
    let format = PcmFormat::new(48000, 2).unwrap();
    assert!(run_synthetic(format, &settings(), || Err("cancelled".into())).is_err());
}

#[test]
fn final_software_sink_retains_pcm32_low_bits_and_float64_words_without_channel_swaps() {
    let (producer, consumer) = pcm_queue(6, 512, true).unwrap();
    let mut output = Output::<i32> {
        producer,
        consumer,
        buffer: vec![0; 1536],
        quantizer: OutputQuantizer::new(QuantizationMode::PreserveExact),
        mono: false,
    };
    let words = [i32::MIN, 1, -1, 0x1234567, 0, i32::MAX];
    let pcm: Vec<_> = words.iter().map(|n| f64::from(*n) / 2147483648.).collect();
    output.push(&pcm).unwrap();
    assert_eq!(&output.buffer[..6], &words);
    let (producer, consumer) = pcm_queue(2, 512, true).unwrap();
    let mut output = Output::<f64> {
        producer,
        consumer,
        buffer: vec![0.; 512],
        quantizer: OutputQuantizer::default(),
        mono: false,
    };
    let samples = [0.125 + 2f64.powi(-50), -0.5 + 2f64.powi(-52)];
    output.push(&samples).unwrap();
    assert_eq!(
        output.buffer[..2]
            .iter()
            .map(|n| n.to_bits())
            .collect::<Vec<_>>(),
        samples.map(f64::to_bits)
    );
}
