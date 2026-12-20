use super::{PcmStreamDecoder, fixtures::Source, probe_file};
use std::fs::File;
use symphonia::core::formats::FormatOptions;
use symphonia::core::probe::Hint;

const FRAMES: u32 = 4099;

fn aiff(stored_frames: u32, trailing: &[u8]) -> Vec<u8> {
    let mut body = b"AIFFCOMM".to_vec();
    body.extend(18_u32.to_be_bytes());
    body.extend(2_u16.to_be_bytes());
    body.extend(FRAMES.to_be_bytes());
    body.extend(16_u16.to_be_bytes());
    body.extend([0x40, 0x0e, 0xac, 0x44, 0, 0, 0, 0, 0, 0]);
    body.extend(b"SSND");
    body.extend((8 + stored_frames * 4).to_be_bytes());
    body.extend([0; 8]);
    for frame in 0..stored_frames as i16 {
        body.extend(frame.to_be_bytes());
        body.extend((-frame).to_be_bytes());
    }
    body.extend(trailing);
    let mut file = b"FORM".to_vec();
    file.extend((body.len() as u32).to_be_bytes());
    file.extend(body);
    file
}

fn assert_complete_audio(source: &Source) {
    let expected: Vec<f32> = (0..FRAMES as i16)
        .flat_map(|frame| [f32::from(frame) / 32768.0, f32::from(-frame) / 32768.0])
        .collect();
    for open in [PcmStreamDecoder::open, PcmStreamDecoder::open_for_playback] {
        let mut reader = open(source.path()).unwrap();
        let mut actual = Vec::new();
        while let Some(pcm) = reader.next_chunk().unwrap() {
            actual.extend(pcm);
        }
        assert_eq!(actual.len(), expected.len());
        assert!(actual == expected, "AIFF samples changed");
    }
}

#[test]
fn aiff_with_sound_chunk_last_decodes_to_the_end() {
    assert_complete_audio(&Source::new(&aiff(FRAMES, &[])));
}

#[test]
fn aiff_metadata_after_sound_never_reaches_pcm() {
    let mut tag = b"ID3 ".to_vec();
    tag.extend(10_u32.to_be_bytes());
    tag.extend(b"ID3\x04\0\0\0\0\0\0");
    assert_complete_audio(&Source::new(&aiff(FRAMES, &tag)));
}

#[test]
fn aiff_probe_and_track_use_the_same_comm_frame_count() {
    let source = Source::new(&aiff(FRAMES, &[]));
    let file = File::open(source.path()).unwrap();
    let probed = probe_file(file, &Hint::new(), &FormatOptions::default()).unwrap();
    assert_eq!(probed.params.n_frames, Some(u64::from(FRAMES)));
    assert_eq!(
        probed.format.tracks()[0].codec_params.n_frames,
        Some(u64::from(FRAMES))
    );
}

#[test]
fn aiff_with_truncated_samples_or_chunk_headers_is_refused() {
    let whole = aiff(FRAMES, &[]);
    let fewer = aiff(FRAMES - 1, &[]);
    for bytes in [&fewer, &whole[..whole.len() - 4], &whole[..30]] {
        let source = Source::new(bytes);
        assert!(PcmStreamDecoder::open(source.path()).is_err());
    }
}
