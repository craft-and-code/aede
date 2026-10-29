use super::*;
use symphonia::core::formats::Packet;

#[test]
fn pcm_factory_checks_completion_overrun_and_reset_in_the_sample_clock() {
    use symphonia::core::{
        audio::Channels,
        codecs::{CODEC_TYPE_PCM_F32LE, CodecParameters},
        units::TimeBase,
    };
    let mut params = CodecParameters::new();
    params
        .for_codec(CODEC_TYPE_PCM_F32LE)
        .with_sample_rate(48000)
        .with_channels(Channels::FRONT_LEFT)
        .with_time_base(TimeBase::new(1, 48000))
        .with_n_frames(2)
        .with_max_frames_per_packet(4);
    let one = Packet::new_from_slice(0, 0, 1, &0.25_f32.to_le_bytes());
    let three = Packet::new_from_slice(0, 0, 3, &[0; 12]);
    let mut complete = make_decoder(&params, &DecoderOptions::default()).unwrap();
    complete.decode(&one).unwrap();
    complete.decode(&one).unwrap();
    assert_eq!(complete.finalize().verify_ok, Some(true));
    for reset in [false, true] {
        let mut short = make_decoder(&params, &DecoderOptions::default()).unwrap();
        short.decode(&one).unwrap();
        if reset {
            short.reset();
            short.decode(&one).unwrap();
        }
        assert_eq!(short.finalize().verify_ok, Some(false));
        short.reset();
        assert!(short.decode(&one).is_err());
        assert_eq!(short.last_decoded().frames(), 0);
    }
    let mut overrun = make_decoder(&params, &DecoderOptions::default()).unwrap();
    assert!(overrun.decode(&three).is_err());
    assert_eq!(overrun.last_decoded().frames(), 0);
    assert_eq!(overrun.finalize().verify_ok, Some(false));

    // Matroska ticks are a duration hint, not an exact count of PCM samples.
    params.time_base = Some(TimeBase::new(1, 1000));
    let mut coarse = make_decoder(&params, &DecoderOptions::default()).unwrap();
    assert_eq!(coarse.decode(&three).unwrap().frames(), 3);
    assert_eq!(coarse.finalize().verify_ok, None);
}

struct RefusingCodec(Box<dyn Decoder>, bool);
impl Decoder for RefusingCodec {
    fn try_new(
        _: &symphonia::core::codecs::CodecParameters,
        _: &DecoderOptions,
    ) -> symphonia::core::errors::Result<Self> {
        unreachable!()
    }
    fn supported_codecs() -> &'static [symphonia::core::codecs::CodecDescriptor] {
        &[]
    }
    fn codec_params(&self) -> &symphonia::core::codecs::CodecParameters {
        self.0.codec_params()
    }
    fn reset(&mut self) {
        self.0.reset();
    }
    fn decode(
        &mut self,
        _: &Packet,
    ) -> symphonia::core::errors::Result<symphonia::core::audio::AudioBufferRef<'_>> {
        if self.1 {
            Err(SymError::IoError(std::io::ErrorKind::UnexpectedEof.into()))
        } else {
            Err(SymError::DecodeError("test codec refusal"))
        }
    }
    fn finalize(&mut self) -> symphonia::core::codecs::FinalizeResult {
        self.0.finalize()
    }
    fn last_decoded(&self) -> symphonia::core::audio::AudioBufferRef<'_> {
        self.0.last_decoded()
    }
}

#[test]
fn generic_codec_errors_are_reported_and_retire_instead_of_becoming_eof() {
    let file = crate::test_support::Wave::new(&[0.25; 2048], 1);
    for truncated in [false, true] {
        let mut pcm = SymphoniaDecoder::from_file(&file.0, File::open(&file.0).unwrap()).unwrap();
        pcm.decoder = Box::new(RefusingCodec(pcm.decoder, truncated));
        assert!(pcm.next_chunk_admitted(|| Ok(())).is_err());
        assert!(pcm.next_chunk_admitted(|| Ok(())).is_err());
    }
}

#[test]
fn non_finite_pcm_retires_the_reader_before_a_later_eof() {
    let file = crate::test_support::Wave::new(&[f32::NAN; 32], 1);
    let mut pcm = SymphoniaDecoder::from_file(&file.0, File::open(&file.0).unwrap()).unwrap();
    assert!(pcm.next_chunk_admitted(|| Ok(())).is_err());
    assert!(pcm.next_chunk_admitted(|| Ok(())).is_err());
}

#[test]
fn codec_factory_guard_retires_any_codec_failure_and_reset_cannot_reuse_it() {
    let file = crate::test_support::Wave::new(&[0.25; 32], 1);
    let pcm = SymphoniaDecoder::from_file(&file.0, File::open(&file.0).unwrap()).unwrap();
    let mut guarded =
        guard::GuardedDecoder::new(Box::new(RefusingCodec(pcm.decoder, false))).unwrap();
    let packet = Packet::new_from_slice(0, 0, 1, &[]);
    assert!(matches!(
        guarded.decode(&packet),
        Err(SymError::DecodeError(_))
    ));
    guarded.reset();
    assert!(matches!(
        guarded.decode(&packet),
        Err(SymError::ResetRequired)
    ));
    assert_eq!(guarded.finalize().verify_ok, Some(false));
}

#[test]
fn vorbis_padding_cannot_silently_exceed_the_last_decoded_packet() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/format-parity/stereo-vorbis.mka");
    let mut probed = probe_file(
        File::open(path).unwrap(),
        &Hint::new(),
        &FormatOptions {
            enable_gapless: true,
            ..Default::default()
        },
    )
    .unwrap();
    let mut codec = make_decoder(&probed.params, &DecoderOptions::default()).unwrap();
    let mut packets = Vec::new();
    while let Ok(packet) = probed.format.next_packet() {
        packets.push(packet);
    }
    let last = packets.len() - 1;
    for (i, packet) in packets.iter_mut().enumerate() {
        if i == last {
            packet.trim_end = 5760;
            assert!(codec.decode(packet).is_err());
        } else {
            codec.decode(packet).unwrap();
        }
    }
}

#[test]
fn native_codec_panics_become_errors_and_retire_before_another_publication() {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/native-alac/stereo24.m4a");
    let mut format = symphonia::default::get_probe()
        .format(
            &Hint::new(),
            MediaSourceStream::new(Box::new(File::open(path).unwrap()), Default::default()),
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .unwrap()
        .format;
    let params = format.default_track().unwrap().codec_params.clone();
    let packet = format.next_packet().unwrap();
    let mut codec = make_decoder(&params, &DecoderOptions::default()).unwrap();
    assert!(codec.decode(&packet).unwrap().frames() > 0);
    let mut data = packet.data.to_vec();
    // An impossible decoded extent triggers a bounds check in all build profiles.
    data[2] ^= 16;
    let corrupt = Packet::new_from_boxed_slice(
        packet.track_id(),
        packet.ts() + packet.dur(),
        packet.dur(),
        data.into_boxed_slice(),
    );
    let result = catch_unwind(AssertUnwindSafe(|| {
        codec.decode(&corrupt).map(|b| b.frames())
    }));
    assert!(
        result.is_ok(),
        "a malformed ALAC packet must not unwind into its caller"
    );
    assert!(result.unwrap().is_err());
    assert_eq!(codec.last_decoded().frames(), 0);
    assert!(codec.decode(&packet).is_err());
    codec.reset();
    assert!(
        codec.decode(&packet).is_err(),
        "panic retirement requires a new codec"
    );
    assert_eq!(codec.finalize().verify_ok, Some(false));
}

#[test]
fn alac_media_coverage_survives_reset_but_cannot_certify_an_absent_tail() {
    fn source() -> Box<dyn FormatReader> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/native-alac/stereo24-clock48k.m4a");
        symphonia::default::get_probe()
            .format(
                &Hint::new(),
                MediaSourceStream::new(Box::new(File::open(path).unwrap()), Default::default()),
                &FormatOptions::default(),
                &MetadataOptions::default(),
            )
            .unwrap()
            .format
    }
    let mut format = source();
    let params = format.default_track().unwrap().codec_params.clone();
    let first = format.next_packet().unwrap();
    let mut retired = make_decoder(&params, &DecoderOptions::default()).unwrap();
    assert!(retired.decode(&first).is_ok());
    assert_eq!(retired.finalize().verify_ok, Some(false));
    assert_eq!(retired.last_decoded().frames(), 0);
    retired.reset();
    assert!(retired.decode(&first).is_err());

    let mut codec = make_decoder(&params, &DecoderOptions::default()).unwrap();
    assert!(codec.decode(&first).is_ok());
    codec.reset();
    let mut format = source();
    let mut frames = 0;
    while let Ok(packet) = format.next_packet() {
        frames += codec.decode(&packet).unwrap().frames();
    }
    assert_eq!(frames, 48013);
    assert_eq!(codec.finalize().verify_ok, Some(true));
}

#[test]
fn alac_packet_gaps_overlaps_and_timestamp_overflow_retire_the_codec() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/native-alac/stereo24-clock48k.m4a");
    let mut format = symphonia::default::get_probe()
        .format(
            &Hint::new(),
            MediaSourceStream::new(Box::new(File::open(path).unwrap()), Default::default()),
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .unwrap()
        .format;
    let params = format.default_track().unwrap().codec_params.clone();
    let first = format.next_packet().unwrap();
    for timestamp in [0, first.dur() + 1, u64::MAX] {
        let mut codec = make_decoder(&params, &DecoderOptions::default()).unwrap();
        assert!(codec.decode(&first).is_ok());
        let displaced = Packet::new_from_boxed_slice(
            first.track_id(),
            timestamp,
            first.dur(),
            first.data.clone(),
        );
        assert!(codec.decode(&displaced).is_err());
        assert_eq!(codec.last_decoded().frames(), 0);
        codec.reset();
        assert!(codec.decode(&first).is_err());
        assert_eq!(codec.finalize().verify_ok, Some(false));
    }
}
