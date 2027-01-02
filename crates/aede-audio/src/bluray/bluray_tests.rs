use super::*;
use std::fs;

static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub(super) const PID: u16 = 0x1100;
/// First presentation time FFmpeg writes, on the 45-kHz playlist clock.
pub(super) const ORIGIN: u32 = 63_000;

macro_rules! fixture {
    ($name:literal) => {
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/bluray/",
            $name
        ))
        .as_slice()
    };
}

pub(super) struct Disc(pub(super) PathBuf);

impl Drop for Disc {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(super) type Item<'a> = (&'a str, u32, u32, &'a [(u16, u8, u8)]);

impl Disc {
    pub(super) fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "aede-bluray-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir_all(root.join("PLAYLIST")).unwrap();
        fs::create_dir_all(root.join("STREAM")).unwrap();
        Self(root)
    }

    pub(super) fn clip(&self, name: &str, data: &[u8]) {
        fs::write(self.0.join("STREAM").join(name), data).unwrap();
    }

    pub(super) fn playlist(&self, name: &str, items: &[Item], marks: &[(u16, u32)]) -> PathBuf {
        let path = self.0.join("PLAYLIST").join(name);
        fs::write(&path, playlist(items, marks)).unwrap();
        path
    }

    /// One programme over a fixture whose audio lasts `ticks`.
    fn single(&self, data: &[u8], ticks: u32, marks: &[u32]) -> Programme {
        self.clip("00001.m2ts", data);
        let marks: Vec<_> = marks.iter().map(|at| (0, ORIGIN + at)).collect();
        let streams = [(PID, 0x80, 0x31)];
        let items = [("00001", ORIGIN, ORIGIN + ticks, streams.as_slice())];
        Programme::open(&self.playlist("00000.mpls", &items, &marks)).unwrap()
    }
}

pub(super) fn playlist(items: &[Item], marks: &[(u16, u32)]) -> Vec<u8> {
    let mut list = vec![0; 6];
    list.extend((items.len() as u16).to_be_bytes());
    list.extend([0, 0]);
    for (clip, start, end, streams) in items {
        let mut item = clip.as_bytes().to_vec();
        item.extend(b"M2TS\0\x01\0");
        item.extend(start.to_be_bytes());
        item.extend(end.to_be_bytes());
        item.resize(32, 0);
        let mut table = vec![0; 16];
        table[5] = streams.len() as u8;
        for (pid, coding, format) in *streams {
            table.extend([9, 1]);
            table.extend(pid.to_be_bytes());
            table.extend([0; 6]);
            table.extend([5, *coding, *format]);
            table.extend(b"eng");
        }
        item.extend(table);
        list.extend((item.len() as u16).to_be_bytes());
        list.extend(item);
    }
    let mut data = b"MPLS0200".to_vec();
    data.extend(40u32.to_be_bytes());
    data.extend((40 + list.len() as u32).to_be_bytes());
    data.resize(40, 0);
    data.extend(list);
    data.extend([0; 4]);
    data.extend((marks.len() as u16).to_be_bytes());
    for (item, at) in marks {
        data.extend([0, 1]);
        data.extend(item.to_be_bytes());
        data.extend(at.to_be_bytes());
        data.extend([0xff, 0xff, 0, 0, 0, 0]);
    }
    data
}

fn read(reader: &mut Reader) -> io::Result<Vec<f64>> {
    let mut all = Vec::new();
    while let Some(chunk) = reader.next_chunk()? {
        all.extend(chunk);
    }
    Ok(all)
}

fn pcm16(data: &[u8]) -> Vec<f64> {
    let samples = data.as_chunks::<2>().0.iter();
    samples
        .map(|b| f64::from(i16::from_le_bytes(*b)) / 32_768.0)
        .collect()
}

fn pcm32(data: &[u8]) -> Vec<f64> {
    let samples = data.as_chunks::<4>().0.iter();
    samples
        .map(|b| f64::from(i32::from_le_bytes(*b)) / 2_147_483_648.0)
        .collect()
}

/// Exactly a tenth of a second; the encoder pads its last packet beyond it.
fn stereo() -> Vec<f64> {
    let mut samples = pcm32(fixture!("stereo24.pcm"));
    samples.truncate(4_800 * 2);
    samples
}

/// Spread the audio out as a picture stream would, so that seeking must bisect.
fn spread(data: &[u8], filler: usize) -> Vec<u8> {
    let mut null = vec![0xff; 192];
    null[4..8].copy_from_slice(&[0x47, 0x1f, 0xff, 0x10]);
    let mut out = Vec::new();
    for packet in data.as_chunks::<192>().0 {
        out.extend(packet);
        for _ in 0..filler {
            out.extend(&null);
        }
    }
    out
}

#[test]
fn pcm_matches_an_independent_decoder_for_each_layout_and_precision() {
    for (clip, expected, format) in [
        (fixture!("stereo24.m2ts"), stereo(), (48_000, 2, 0x3, 24)),
        (
            fixture!("surround16.m2ts"),
            pcm16(fixture!("surround16.pcm")),
            (48_000, 6, 0x60f, 16),
        ),
        (
            fixture!("surround71.m2ts"),
            pcm16(fixture!("surround71.pcm")),
            (48_000, 8, 0x63f, 16),
        ),
    ] {
        let disc = Disc::new();
        let frames = expected.len() as u64 / format.1 as u64;
        let programme = disc.single(clip, (frames * 45_000 / format.0 as u64) as u32, &[]);
        let found = programme.format();
        assert_eq!(
            (
                found.sample_rate,
                found.channels,
                found.channel_mask,
                found.bits
            ),
            format
        );
        assert_eq!(programme.frames(), frames);
        assert_eq!(programme.chapters(), [(0, frames)]);
        let mut reader = Reader::new(programme, 0, frames).unwrap();
        assert!(read(&mut reader).unwrap() == expected);
    }
}

#[test]
fn chapters_join_without_losing_or_repeating_a_sample() {
    let disc = Disc::new();
    let expected = stereo();
    // Unaligned marks fall inside elementary packets.
    let programme = disc.single(fixture!("stereo24.m2ts"), 4_500, &[0, 1_001, 2_777]);
    // Every mark is near the end here, so only the closing one is folded in.
    assert_eq!(programme.chapters(), [(0, 1_068), (1_068, 4_800)]);
    let mut joined = Vec::new();
    for (start, end) in [(0, 1_068), (1_068, 2_962), (2_962, 4_800)] {
        let mut reader = Reader::new(programme.clone(), start, end).unwrap();
        joined.extend(read(&mut reader).unwrap());
    }
    assert!(joined == expected);
}

#[test]
fn seeking_lands_on_the_exact_sample_among_picture_packets() {
    let disc = Disc::new();
    let expected = stereo();
    let programme = disc.single(&spread(fixture!("stereo24.m2ts"), 90), 4_500, &[]);
    let mut reader = Reader::new(programme, 100, 4_800).unwrap();
    for frame in [0, 3_321, 1, 259, 260, 4_699, 2_000] {
        assert_eq!(reader.seek(frame), frame);
        let chunk = reader.next_chunk().unwrap().unwrap();
        let at = (100 + frame as usize) * 2;
        assert!(chunk == expected[at..at + chunk.len()], "frame {frame}");
    }
    assert_eq!(reader.seek(u64::MAX), 4_700);
    assert!(reader.next_chunk().unwrap().is_none());
}

#[test]
fn clips_follow_each_other_and_a_trailing_silent_clip_is_left_out() {
    let disc = Disc::new();
    let expected = stereo();
    for name in ["00001.m2ts", "00002.M2TS", "00003.m2ts"] {
        disc.clip(name, fixture!("stereo24.m2ts"));
    }
    let pcm = [(PID, 0x80, 0x34)];
    let path = disc.playlist(
        "00000.mpls",
        &[
            ("00001", ORIGIN, ORIGIN + 4_500, &pcm),
            ("00002", ORIGIN + 450, ORIGIN + 4_500, &pcm),
            ("00003", ORIGIN, ORIGIN + 45_000, &[]),
        ],
        &[(0, ORIGIN), (2, ORIGIN)],
    );
    let programme = Programme::open(&path).unwrap();
    assert_eq!(programme.frames(), 4_800 + 4_320);
    assert_eq!(
        programme.encoded_size(),
        2 * fixture!("stereo24.m2ts").len() as u64
    );
    let mut reader = Reader::new(programme, 0, 9_120).unwrap();
    assert!(read(&mut reader).unwrap() == [&expected[..], &expected[960..]].concat());

    let path = disc.playlist(
        "00001.mpls",
        &[
            ("00001", ORIGIN, ORIGIN + 4_500, &pcm),
            ("00003", ORIGIN, ORIGIN + 4_500, &[]),
            ("00002", ORIGIN, ORIGIN + 4_500, &pcm),
        ],
        &[],
    );
    assert!(Programme::open(&path).is_err());
}

#[test]
fn a_short_missing_tail_is_silent_but_truncated_audio_is_an_error() {
    let disc = Disc::new();
    let expected = pcm32(fixture!("stereo24.pcm"));
    let programme = disc.single(fixture!("stereo24.m2ts"), 9_000, &[]);
    let decoded = read(&mut Reader::new(programme, 0, 9_600).unwrap()).unwrap();
    assert_eq!(decoded.len(), 9_600 * 2);
    assert!(decoded[..expected.len()] == expected);
    assert!(
        decoded[expected.len()..]
            .iter()
            .all(|sample| *sample == 0.0)
    );

    let programme = disc.single(fixture!("stereo24.m2ts"), 90_000, &[]);
    let mut reader = Reader::new(programme, 0, 96_000).unwrap();
    assert!(read(&mut reader).is_err());
    assert!(reader.next_chunk().is_err(), "a failed reader stays failed");
}

#[test]
fn damaged_or_replaced_clips_are_refused() {
    let clip = fixture!("stereo24.m2ts");
    let audio: Vec<usize> = (0..clip.len() / 192)
        .filter(|i| clip[i * 192 + 5] & 0x1f == 0x11 && clip[i * 192 + 6] == 0)
        .collect();
    let mut dropped = clip.to_vec();
    dropped.drain(audio[40] * 192..(audio[40] + 1) * 192);
    let mut scrambled = clip.to_vec();
    scrambled[audio[40] * 192 + 7] |= 0x80;
    let mut unsynchronized = clip.to_vec();
    unsynchronized[audio[40] * 192 + 4] = 0;
    for damaged in [dropped, scrambled, unsynchronized] {
        let disc = Disc::new();
        let programme = disc.single(&damaged, 4_500, &[]);
        assert!(read(&mut Reader::new(programme, 0, 4_800).unwrap()).is_err());
    }

    let disc = Disc::new();
    let programme = disc.single(clip, 4_500, &[]);
    disc.clip("00001.m2ts", &clip[..clip.len() - 192]);
    assert!(read(&mut Reader::new(programme, 0, 4_800).unwrap()).is_err());
}

#[test]
fn stereo_pcm_is_preferred_and_unsupported_audio_is_named() {
    let disc = Disc::new();
    disc.clip("00001.m2ts", fixture!("stereo24.m2ts"));
    let open = |streams: &[(u16, u8, u8)]| {
        let items = [("00001", ORIGIN, ORIGIN + 4_500, streams)];
        Programme::open(&disc.playlist("00000.mpls", &items, &[]))
    };
    let streams = [
        (0x1105, 0x83, 0x61),
        (0x1106, 0x80, 0x61),
        (PID, 0x80, 0x34),
    ];
    assert_eq!(open(&streams).unwrap().format().channels, 2);
    let error = open(&[(PID, 0x86, 0x34), (0x1101, 0x83, 0x61)]).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::Unsupported);
    assert!(error.to_string().contains("DTS-HD, TrueHD"), "{error}");
}

#[test]
fn only_distinct_programmes_are_listed() {
    let disc = Disc::new();
    let pcm = [(PID, 0x80, 0x34)];
    let minute = 60 * 45_000;
    let film = [("00001", 0, 5 * minute, pcm.as_slice())];
    disc.playlist("00000.mpls", &film, &[]);
    disc.playlist("00001.mpls", &film, &[]);
    disc.playlist("00002.mpls", &[("00002", 0, minute - 1, &pcm)], &[]);
    let menu = ("00003", 0, 2 * minute, pcm.as_slice());
    disc.playlist("00003.mpls", &[menu, menu], &[]);
    disc.playlist("00004.MPLS", &[("00004", 0, minute, &pcm)], &[]);
    disc.playlist("._00005.mpls", &film, &[]);
    fs::write(disc.0.join("PLAYLIST/00006.mpls"), b"MPLS").unwrap();
    let names: Vec<_> = programmes(&disc.0.join("PLAYLIST"))
        .unwrap()
        .iter()
        .map(|path| path.file_name().unwrap().to_str().unwrap().to_owned())
        .collect();
    assert_eq!(names, ["00000.mpls", "00004.MPLS", "00006.mpls"]);
}

#[test]
fn truncated_or_altered_input_never_panics() {
    let valid = playlist(
        &[("00001", ORIGIN, ORIGIN + 4_500, &[(PID, 0x80, 0x34)])],
        &[(0, ORIGIN)],
    );
    let disc = Disc::new();
    disc.clip("00001.m2ts", fixture!("stereo24.m2ts"));
    let path = disc.0.join("PLAYLIST/00000.mpls");
    for length in 0..valid.len() {
        fs::write(&path, &valid[..length]).unwrap();
        assert!(Programme::open(&path).is_err(), "length {length}");
    }
    for at in 0..valid.len() {
        let mut altered = valid.clone();
        altered[at] ^= 0xff;
        fs::write(&path, altered).unwrap();
        if let Ok(programme) = Programme::open(&path) {
            let _ = programme.chapters();
        }
    }
}
