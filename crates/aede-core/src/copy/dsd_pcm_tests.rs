use super::*;
use std::path::PathBuf;
struct Directory(PathBuf);
impl Directory {
    fn new() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "aede-dsd-pcm-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}
impl Drop for Directory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../aede-audio/tests/fixtures/sacd")
        .join(name)
}
fn pcm(path: &Path) -> (u32, usize, Option<u32>, Vec<f32>) {
    let mut reader = aede_audio::decode::PcmStreamDecoder::open(path).unwrap();
    let format = (reader.sample_rate, reader.channels, reader.channel_mask);
    let mut samples = Vec::new();
    while let Some(block) = reader.next_chunk().unwrap() {
        samples.extend(block);
    }
    (format.0, format.1, format.2, samples)
}

#[cfg(unix)]
#[test]
fn pcm_conversion_refuses_an_in_place_image_edit_with_a_restored_mtime() {
    use std::io::{Read, Seek, SeekFrom};

    let directory = Directory::new();
    let path = directory.0.join("source.iso");
    std::fs::copy(fixture("raw-stereo.iso"), &path).unwrap();
    let image = aede_audio::dsd::sacd::Image::open(&path).unwrap();
    let track = &image.areas[0].tracks[0];
    let selection = crate::sacd::Selection {
        area: 0,
        track: 0,
        first_frame: track.start_frame,
        frames: track.frames,
    };
    let source = Source::open(&path, Some(selection), Default::default()).unwrap();
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
        .unwrap();
    let mut byte = [0];
    file.read_exact(&mut byte).unwrap();
    let original = source.snapshot.modified().unwrap();
    let time = std::fs::FileTimes::new().set_modified(original);
    for _ in 0..=100 {
        file.seek(SeekFrom::Start(0)).unwrap();
        file.write_all(&[byte[0] ^ 1]).unwrap();
        file.set_times(time).unwrap();
        if !crate::scan::same_file_snapshot(&source.snapshot, &file.metadata().unwrap()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    let after = file.metadata().unwrap();
    assert_eq!(after.modified().unwrap(), original);
    assert_eq!(after.len(), source.snapshot.len());
    assert!(source.current().unwrap_err().contains("DSD source changed"));
}

#[test]
fn individual_raw_and_dst_tracks_export_exact_pcm24_wav_and_flac_with_their_named_channels() {
    let directory = Directory::new();
    let ffmpeg = super::super::transcode::find_ffmpeg();
    if std::env::var_os("AEDE_REQUIRE_FFMPEG").is_some() {
        assert!(ffmpeg.is_some());
    }
    for name in ["raw-stereo.iso", "dst-stereo.iso", "dual-area.iso"] {
        let path = fixture(name);
        let original = std::fs::read(&path).unwrap();
        let image = aede_audio::dsd::sacd::Image::open(&path).unwrap();
        for (area, program) in image.areas.iter().enumerate() {
            for (index, track) in program.tracks.iter().enumerate() {
                let selection = crate::sacd::Selection {
                    area: area as u8,
                    track: index as u8,
                    first_frame: track.start_frame,
                    frames: track.frames,
                };
                let wav = directory.0.join(format!("{name}-{area}-{index}.wav"));
                export_sacd_pcm(&path, selection, &wav, Target::Wav, None).unwrap();
                let (rate, channels, mask, written) = pcm(&wav);
                let raw =
                    RawSource::from_sacd_selection(File::open(&path).unwrap(), selection.native())
                        .unwrap();
                let mut native = Decoder::from_source(raw, Profile::Listening).unwrap();
                assert_eq!(rate, RATE);
                assert_eq!(channels, native.info().channels);
                assert_eq!(mask, Some(native.info().channel_mask));
                let mut reference = Vec::new();
                while let Some(block) = native.next_chunk(|| Ok(())).unwrap() {
                    reference.extend(block);
                }
                assert_eq!(written.len(), reference.len());
                for (got, wanted) in written.iter().zip(&reference) {
                    assert!(
                        (got - wanted).abs() <= 2.0 / 8_388_608.,
                        "quantization must remain within two PCM24 LSBs"
                    );
                }
                assert_eq!(
                    std::fs::metadata(&wav).unwrap().len(),
                    sacd_pcm_size(selection, Some(channels as u16)).unwrap()
                );
                if let Some(ffmpeg) = &ffmpeg {
                    let flac = wav.with_extension("flac");
                    export_sacd_pcm(&path, selection, &flac, Target::Flac, Some(ffmpeg)).unwrap();
                    assert_eq!(
                        crate::playback::decoder::FileDecoder::open_native(&flac)
                            .unwrap()
                            .channel_layout()
                            .mask(),
                        mask
                    );
                    let actual = pcm(&flac);
                    assert_eq!((actual.0, actual.1, actual.2), (rate, channels, mask));
                    assert_eq!(actual.3.len(), written.len());
                    assert!(
                        actual.3.iter().zip(&written).all(|(a, b)| a == b),
                        "FLAC must retain every quantized PCM24 sample"
                    );
                }
            }
        }
        assert_eq!(std::fs::read(&path).unwrap(), original);
    }
}
#[test]
fn stale_selection_encoder_failure_changed_source_and_large_riff_are_explicit_errors() {
    let directory = Directory::new();
    let source = directory.0.join("source.iso");
    std::fs::copy(fixture("dst-stereo.iso"), &source).unwrap();
    let selection = crate::sacd::Selection {
        area: 0,
        track: 0,
        first_frame: 150,
        frames: 2,
    };
    let stale = crate::sacd::Selection {
        frames: 3,
        ..selection
    };
    let output = directory.0.join("output.wav");
    assert!(export_sacd_pcm(&source, stale, &output, Target::Wav, None).is_err());
    assert!(!output.exists());
    assert!(
        export_sacd_pcm(
            &source,
            selection,
            &output,
            Target::Flac,
            Some("/missing/encoder")
        )
        .is_err()
    );
    assert!(!output.exists());
    let mut reader = Source::open(&source, Some(selection), Default::default()).unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&source)
        .unwrap()
        .set_len(0)
        .unwrap();
    assert!(reader.write(&mut Vec::new()).is_err());
    assert!(
        wave_header(u64::from(RATE) * 60 * 60, 6, 0x60f, RATE)
            .unwrap_err()
            .contains("RIFF")
    );
    assert!(wave_size(u64::MAX, 6).is_err());
}
#[test]
fn staged_original_dff_uses_the_same_pcm_profile_in_the_conversion_pipeline() {
    let directory = Directory::new();
    let path = fixture("dst-stereo.iso");
    let selection = crate::sacd::Selection {
        area: 0,
        track: 1,
        first_frame: 152,
        frames: 4,
    };
    let dff = directory.0.join("source.dff");
    super::super::export_sacd(&path, selection, &dff).unwrap();
    let selected = directory.0.join("selected.wav");
    export_sacd_pcm(&path, selection, &selected, Target::Wav, None).unwrap();
    let converted = directory.0.join("converted.wav");
    super::super::transcode::convert("unused-for-native-wav", &dff, &converted, Target::Wav, None)
        .unwrap();
    assert_eq!(
        std::fs::read(&selected).unwrap(),
        std::fs::read(&converted).unwrap()
    );
}

#[test]
fn standalone_five_channel_and_higher_rate_dst_exports_keep_the_same_quantized_pcm() {
    let Some(ffmpeg) = super::super::transcode::find_ffmpeg() else {
        assert!(std::env::var_os("AEDE_REQUIRE_FFMPEG").is_none());
        return;
    };
    let directory = Directory::new();
    for name in ["surround5-64.dff", "stereo128.dff", "stereo256.dff"] {
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../aede-audio/tests/fixtures/dst")
            .join(name);
        let wav = directory.0.join(format!("{name}.wav"));
        let flac = directory.0.join(format!("{name}.flac"));
        encode(&source, None, &wav, Target::Wav, None).unwrap();
        encode(&source, None, &flac, Target::Flac, Some(&ffmpeg)).unwrap();
        let expected = pcm(&wav);
        let actual = pcm(&flac);
        assert_eq!(
            (actual.0, actual.1, actual.2),
            (expected.0, expected.1, expected.2)
        );
        assert_eq!(actual.3.len(), expected.3.len());
        assert!(
            actual.3.iter().zip(&expected.3).all(|(a, b)| a == b),
            "{name}: every PCM24 sample must survive FLAC"
        );
    }
}

#[test]
fn partial_mono_dsf_bits_export_only_valid_pcm_frames_with_riff_word_padding() {
    let directory = Directory::new();
    let ffmpeg = super::super::transcode::find_ffmpeg();
    if std::env::var_os("AEDE_REQUIRE_FFMPEG").is_some() {
        assert!(ffmpeg.is_some());
    }
    let original = include_bytes!("../../../aede-audio/tests/fixtures/tone.dsf");
    for bits in [1u64, 31, 32, 33, 65] {
        let mut bytes = original[..92 + 4096].to_vec();
        let length = bytes.len() as u64;
        bytes[12..20].copy_from_slice(&length.to_le_bytes());
        bytes[20..28].fill(0);
        bytes[64..72].copy_from_slice(&bits.to_le_bytes());
        bytes[84..92].copy_from_slice(&4108u64.to_le_bytes());
        let source = directory.0.join(format!("mono-{bits}.dsf"));
        std::fs::write(&source, &bytes).unwrap();
        let wav = source.with_extension("wav");
        encode(&source, None, &wav, Target::Wav, None).unwrap();
        let expected = pcm(&wav);
        let frames = bits.div_ceil(32);
        assert_eq!((expected.0, expected.1, expected.2), (RATE, 1, Some(4)));
        assert_eq!(expected.3.len() as u64, frames);
        let written = std::fs::read(&wav).unwrap();
        let payload = frames * 3;
        assert_eq!(written.len() as u64, HEADER + payload + (payload & 1));
        assert_eq!(&written[64..68], &(payload as u32).to_le_bytes());
        if payload & 1 != 0 {
            assert_eq!(*written.last().unwrap(), 0);
        }
        super::super::transcode::verify(&wav, Some(0)).unwrap();
        let mut empty = written[..HEADER as usize].to_vec();
        empty[4..8].copy_from_slice(&((HEADER - 8) as u32).to_le_bytes());
        empty[64..68].fill(0);
        let empty_path = directory.0.join("empty.wav");
        std::fs::write(&empty_path, empty).unwrap();
        assert!(super::super::transcode::verify(&empty_path, Some(0)).is_err());
        if let Some(ffmpeg) = &ffmpeg {
            let flac = source.with_extension("flac");
            encode(&source, None, &flac, Target::Flac, Some(ffmpeg)).unwrap();
            assert_eq!(pcm(&flac), expected);
            super::super::transcode::verify(&flac, Some(0)).unwrap();
        }
        assert_eq!(std::fs::read(&source).unwrap(), bytes);
    }
}

#[test]
fn selected_dsd_profiles_preserve_declared_clocks_lengths_and_pcm_across_wav_and_flac() {
    let directory = Directory::new();
    let ffmpeg = super::super::transcode::find_ffmpeg();
    if std::env::var_os("AEDE_REQUIRE_FFMPEG").is_some() {
        assert!(ffmpeg.is_some())
    }
    let path = fixture("dst-stereo.iso");
    let original = std::fs::read(&path).unwrap();
    let image = aede_audio::dsd::sacd::Image::open(&path).unwrap();
    let track = &image.areas[0].tracks[0];
    let selection = crate::sacd::Selection {
        area: 0,
        track: 0,
        first_frame: track.start_frame,
        frames: track.frames,
    };
    for hz in [88200, 176400, 352800] {
        let rate = aede_audio::dsd::ListeningRate::from_hz(hz).unwrap();
        let wav = directory.0.join(format!("{hz}.wav"));
        export_sacd_pcm_with_rate(&path, selection, &wav, Target::Wav, None, rate).unwrap();
        let actual = pcm(&wav);
        assert_eq!(actual.0, hz);
        assert_eq!(
            actual.3.len() as u64,
            u64::from(selection.frames) * u64::from(hz) / 75 * actual.1 as u64
        );
        assert_eq!(
            std::fs::metadata(&wav).unwrap().len(),
            sacd_pcm_size_with_rate(selection, Some(actual.1 as u16), rate).unwrap()
        );
        let mut native = crate::playback::decoder::FileDecoder::open_selected_with_rate(
            &path,
            Some(selection),
            Default::default(),
            rate,
        )
        .unwrap();
        assert_eq!(native.sample_rate(), hz);
        assert_eq!(
            native
                .skip_frames(u64::from(hz) / 100, || false)
                .unwrap()
                .frames,
            u64::from(hz) / 100
        );
        if let Some(ffmpeg) = &ffmpeg {
            let flac = wav.with_extension("flac");
            export_sacd_pcm_with_rate(&path, selection, &flac, Target::Flac, Some(ffmpeg), rate)
                .unwrap();
            assert_eq!(pcm(&flac), actual);
        }
    }
    assert_eq!(std::fs::read(&path).unwrap(), original);
}
