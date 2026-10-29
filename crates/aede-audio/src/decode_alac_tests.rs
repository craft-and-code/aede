use super::*;

#[test]
fn multichannel_count_without_layout_cannot_invent_speaker_roles() {
    for channels in 3..=8 {
        let mut input = source();
        input.extra_data.as_mut().unwrap()[9] = channels;
        assert!(
            parameters(&input).is_err(),
            "{channels} unspecified speakers"
        );
    }
}

fn source() -> CodecParameters {
    let mut cookie = vec![0; 24];
    cookie[..4].copy_from_slice(&4096u32.to_be_bytes());
    cookie[5] = 24;
    cookie[9] = 2;
    cookie[20..].copy_from_slice(&96000u32.to_be_bytes());
    let mut input = CodecParameters::new();
    input.codec = CODEC_TYPE_ALAC;
    input.sample_rate = Some(48000);
    input.n_frames = Some(48013);
    input.extra_data = Some(cookie.into_boxed_slice());
    input
}

#[test]
fn missing_mp4_layout_uses_codec_properties_without_changing_timeline_or_cookie() {
    let input = source();
    let resolved = parameters(&input).unwrap();
    assert_eq!(resolved.sample_rate, Some(96000));
    assert_eq!(resolved.channels.unwrap().count(), 2);
    assert_eq!(resolved.bits_per_sample, Some(24));
    assert_eq!(resolved.n_frames, input.n_frames);
    assert_eq!(resolved.extra_data, input.extra_data);
}

#[test]
fn malformed_alac_configuration_cannot_allocate_or_guess_a_layout() {
    for length in 0..24 {
        let mut input = source();
        input.extra_data = Some(vec![0; length].into_boxed_slice());
        assert!(parameters(&input).is_err());
    }
    for (offset, value) in [(4, 1), (5, 0), (9, 0), (9, 9)] {
        let mut input = source();
        input.extra_data.as_mut().unwrap()[offset] = value;
        assert!(parameters(&input).is_err());
    }
    for range in [0..4, 20..24] {
        let mut input = source();
        input.extra_data.as_mut().unwrap()[range].fill(0);
        assert!(parameters(&input).is_err());
    }
    let mut input = source();
    input.extra_data.as_mut().unwrap()[..4].copy_from_slice(&u32::MAX.to_be_bytes());
    assert!(parameters(&input).is_err());
}

#[test]
fn optional_layout_must_agree_and_matching_demux_layouts_use_codec_properties() {
    let mut input = source();
    let mut cookie = input.extra_data.take().unwrap().into_vec();
    cookie.extend_from_slice(&24u32.to_be_bytes());
    cookie.extend_from_slice(b"chan");
    cookie.extend_from_slice(&0u32.to_be_bytes());
    cookie.extend_from_slice(&((101u32 << 16) | 2).to_be_bytes());
    cookie.extend_from_slice(&[0; 8]);
    input.extra_data = Some(cookie.into_boxed_slice());
    assert!(parameters(&input).is_ok());
    input.extra_data.as_mut().unwrap()[39] = 1;
    assert!(parameters(&input).is_err());
    let mut known = source();
    known.channels = Some(Channels::FRONT_LEFT | Channels::FRONT_RIGHT);
    let resolved = parameters(&known).unwrap();
    assert_eq!(resolved.sample_rate, Some(96000));
    assert_eq!(resolved.channels, known.channels);
    assert_eq!(resolved.bits_per_sample, Some(24));
    assert_eq!(resolved.extra_data, known.extra_data);
}

#[test]
fn prefilled_channels_cannot_bypass_alac_configuration_or_pcm_budget() {
    for invalid_cookie in [None, Some(Box::default())] {
        let mut input = source();
        input.channels = Some(Channels::FRONT_LEFT | Channels::FRONT_RIGHT);
        input.extra_data = invalid_cookie;
        assert!(parameters(&input).is_err());
    }
    for (offset, value) in [(4, 1), (5, 0), (9, 0), (9, 9)] {
        let mut input = source();
        input.channels = Some(Channels::FRONT_LEFT | Channels::FRONT_RIGHT);
        input.extra_data.as_mut().unwrap()[offset] = value;
        assert!(parameters(&input).is_err(), "cookie byte {offset}");
    }
    for range in [0..4, 20..24] {
        let mut input = source();
        input.channels = Some(Channels::FRONT_LEFT | Channels::FRONT_RIGHT);
        input.extra_data.as_mut().unwrap()[range].fill(0);
        assert!(parameters(&input).is_err());
    }
    let mut input = source();
    input.channels = Some(Channels::FRONT_LEFT | Channels::FRONT_RIGHT);
    input.extra_data.as_mut().unwrap()[..4].copy_from_slice(&524_289u32.to_be_bytes());
    assert!(matches!(
        parameters(&input),
        Err(Error::Unsupported("ALAC packet exceeds PCM budget"))
    ));
}

#[test]
fn prefilled_speaker_hints_must_match_the_validated_cookie() {
    let mut input = source();
    input.channels = Some(Channels::FRONT_CENTRE);
    assert!(matches!(
        parameters(&input),
        Err(Error::Unsupported("conflicting ALAC speaker layout"))
    ));

    let mut cookie = input.extra_data.take().unwrap().into_vec();
    cookie[9] = 4;
    cookie.extend_from_slice(&24u32.to_be_bytes());
    cookie.extend_from_slice(b"chan");
    cookie.extend_from_slice(&0u32.to_be_bytes());
    cookie.extend_from_slice(&((116u32 << 16) | 4).to_be_bytes());
    cookie.extend_from_slice(&[0; 8]);
    input.extra_data = Some(cookie.into_boxed_slice());
    // A CAF count-only hint can label the rear-centre PCM as LFE.
    input.channels = Channels::from_bits(0x00f);
    assert!(matches!(
        parameters(&input),
        Err(Error::Unsupported("conflicting ALAC speaker layout"))
    ));
    input.channels = Channels::from_bits(0x107);
    assert_eq!(parameters(&input).unwrap().channels, input.channels);
}

#[test]
fn caf_count_hint_cannot_publish_rear_centre_pcm_as_lfe() {
    let path = std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/native-alac/layout4-16-hint-conflict.caf"
    ));
    let error = super::super::PcmStreamDecoder::open(path)
        .err()
        .expect("CAF must be refused before rear-centre PCM can be published as LFE");
    assert!(
        error
            .to_string()
            .contains("conflicting ALAC speaker layout")
    );
}

#[test]
fn explicit_apple_surround_layouts_require_matching_counts_and_reserved_fields() {
    for (channels, tag, mask) in [
        (3u8, 113u32, 0x007),
        (4, 116, 0x107),
        (5, 120, 0x607),
        (6, 124, 0x60f),
        (7, 142, 0x70f),
        (8, 127, 0x6cf),
    ] {
        let mut input = source();
        let mut cookie = input.extra_data.take().unwrap().into_vec();
        cookie[9] = channels;
        cookie.extend_from_slice(&24u32.to_be_bytes());
        cookie.extend_from_slice(b"chan");
        cookie.extend_from_slice(&0u32.to_be_bytes());
        cookie.extend_from_slice(&((tag << 16) | u32::from(channels)).to_be_bytes());
        cookie.extend_from_slice(&[0; 8]);
        input.extra_data = Some(cookie.into_boxed_slice());
        let resolved = parameters(&input).unwrap();
        assert_eq!(resolved.channels.unwrap().bits(), mask);
        assert_eq!(resolved.extra_data, input.extra_data);
        let mut hinted = input.clone();
        hinted.channels = resolved.channels;
        assert_eq!(parameters(&hinted).unwrap().channels, resolved.channels);
        for offset in [24, 28, 32, 36, 39, 40, 44] {
            for hint in [None, resolved.channels] {
                let mut invalid = input.clone();
                invalid.channels = hint;
                invalid.extra_data.as_mut().unwrap()[offset] ^= 1;
                assert!(
                    parameters(&invalid).is_err(),
                    "{channels} channels, byte {offset}, hint {hint:?}"
                );
            }
        }
        input.extra_data.as_mut().unwrap()[9] = channels - 1;
        assert!(parameters(&input).is_err());
    }
}

#[test]
fn header_only_inspection_keeps_unqualified_and_partial_properties_separate() {
    let mut input = source();
    let cookie = input.extra_data.as_mut().unwrap();
    cookie[..4].fill(0);
    cookie[9] = 6;
    let metadata = read_alac_configuration(cookie).unwrap();
    assert_eq!(
        (metadata.channels, metadata.bit_depth, metadata.sample_rate),
        (6, 24, Some(96000))
    );
    let partial = read_alac_configuration(&cookie[..10]).unwrap();
    assert_eq!((partial.channels, partial.bit_depth), (6, 24));
    assert_eq!(partial.sample_rate, None);
    assert!(parameters(&input).is_err());
}

#[test]
fn exact_media_clocks_count_pcm_frames_without_rounding_coarse_durations() {
    use symphonia::core::units::TimeBase;
    let mut input = parameters(&source()).unwrap();
    input.time_base = Some(TimeBase::new(1, 96000));
    assert_eq!(declared_pcm_frames(&input).unwrap(), Some(48013));
    input.time_base = Some(TimeBase::new(1, 192000));
    input.n_frames = Some(96026);
    assert_eq!(declared_pcm_frames(&input).unwrap(), Some(48013));
    input.time_base = Some(TimeBase::new(2, 384000));
    assert_eq!(declared_pcm_frames(&input).unwrap(), Some(48013));
    input.n_frames = Some(96025);
    assert_eq!(declared_pcm_frames(&input).unwrap(), None);
    input.time_base = Some(TimeBase::new(1, 1000));
    input.n_frames = Some(500);
    assert_eq!(declared_pcm_frames(&input).unwrap(), None);
    for clock in [
        TimeBase { numer: 0, denom: 1 },
        TimeBase { numer: 1, denom: 0 },
    ] {
        input.time_base = Some(clock);
        assert!(declared_pcm_frames(&input).is_err());
    }
}

#[test]
fn packet_pcm_duration_keeps_only_the_uncertainty_of_its_media_clock() {
    use symphonia::core::units::TimeBase;
    for (numer, denom, ticks, frames, valid) in [
        (1, 96000, 4096, 4096, true),
        (1, 96000, 4096, 4095, false),
        (1, 96000, 4096, 4097, false),
        (1, 192000, 8192, 4096, true),
        (1, 192000, 8192, 4095, false),
        (2, 192000, 4096, 4096, true),
        (1, 48000, 1479, 2957, true),
        (1, 48000, 1479, 2959, true),
        (1, 48000, 1479, 2955, false),
        (1, 1000, 43, 4096, true),
        (1, 1000, 43, 4031, false),
        (1, 1000, 43, 4225, false),
    ] {
        let mut params = parameters(&source()).unwrap();
        params.time_base = Some(TimeBase::new(numer, denom));
        let timeline = PacketTimeline::from_parameters(&params).unwrap().unwrap();
        let packet = Packet::new_from_boxed_slice(0, 0, ticks, Box::default());
        assert_eq!(
            timeline.check_pcm_duration(&packet, frames).is_ok(),
            valid,
            "{numer}/{denom}, {ticks} ticks, {frames} PCM frames"
        );
    }
    let mut params = parameters(&source()).unwrap();
    params.sample_rate = Some(u32::MAX);
    params.time_base = Some(TimeBase::new(u32::MAX, u32::MAX));
    let timeline = PacketTimeline::from_parameters(&params).unwrap().unwrap();
    let packet = Packet::new_from_boxed_slice(0, 0, u64::MAX, Box::default());
    assert!(timeline.check_pcm_duration(&packet, u64::MAX).is_err());
}

#[test]
fn explicit_assumption_admits_only_missing_layouts_and_never_changes_source_parameters() {
    for count in 3..=8 {
        let mut input = source();
        input.extra_data.as_mut().unwrap()[9] = count;
        let before = input.extra_data.clone();
        let admitted = parameters_with_policy(&input, true).unwrap();
        assert_eq!(input.extra_data, before);
        assert_eq!(admitted.extra_data.as_ref().unwrap().len(), 48);
        assert!(parameters(&admitted).is_ok());
        assert_eq!(admitted.channels.unwrap().count(), usize::from(count));
        let mut conflicting = admitted.clone();
        conflicting.extra_data.as_mut().unwrap()[39] ^= 1;
        assert!(parameters_with_policy(&conflicting, true).is_err());
        for offset in [4usize, 5, 9] {
            let mut malformed = input.clone();
            malformed.extra_data.as_mut().unwrap()[offset] = 255;
            assert!(parameters_with_policy(&malformed, true).is_err());
        }
        let mut huge = input.clone();
        huge.extra_data.as_mut().unwrap()[..4].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(parameters_with_policy(&huge, true).is_err());
    }
}
#[test]
fn missing_alac_layout_opt_in_decodes_real_three_to_eight_channel_files_without_global_state() {
    use crate::decode::{DecodeOptions, PcmStreamDecoder};
    use std::io::Write;
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/native-alac");
    for n in 3..=8 {
        let filename = if n == 6 {
            "surround16-layout.m4a".to_string()
        } else {
            format!("layout{n}-16.m4a")
        };
        let path = root.join(filename);
        let bytes = std::fs::read(&path).unwrap();
        let positions: Vec<_> = bytes
            .windows(8)
            .enumerate()
            .filter(|(_, b)| &b[..4] == 24u32.to_be_bytes().as_slice() && &b[4..] == b"chan")
            .map(|(i, _)| i)
            .collect();
        assert_eq!(positions.len(), 1);
        let mut missing = bytes.clone();
        let at = positions[0] + 4;
        let config = positions[0] - 36;
        assert_eq!(&missing[config + 4..config + 8], b"alac");
        missing[config..config + 4].copy_from_slice(&36u32.to_be_bytes());
        missing[at..at + 4].copy_from_slice(b"free");
        let temp = std::env::temp_dir().join(format!(
            "aede-alac-layout-opt-{}-{n}.m4a",
            std::process::id()
        ));
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .unwrap();
        file.write_all(&missing).unwrap();
        drop(file);
        assert!(PcmStreamDecoder::open_for_playback(&temp).is_err());
        let mut assumed = PcmStreamDecoder::open_for_playback_with_options(
            &temp,
            DecodeOptions {
                assume_alac_layout: true,
            },
        )
        .unwrap();
        let mut declared = PcmStreamDecoder::open_for_playback(&path).unwrap();
        assert_eq!(assumed.channel_mask, declared.channel_mask);
        assert_eq!(assumed.channels, n);
        loop {
            let a = assumed.next_chunk().unwrap();
            let b = declared.next_chunk().unwrap();
            assert_eq!(a, b);
            if a.is_none() {
                break;
            }
        }
        assert!(
            PcmStreamDecoder::open_for_playback(&temp).is_err(),
            "an opt-in must not change another opening's default"
        );
        assert_eq!(std::fs::read(&temp).unwrap(), missing);
        std::fs::remove_file(temp).unwrap();
    }
}
