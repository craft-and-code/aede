use super::*;
use crate::decode::PcmStreamDecoder;
use std::{
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT: AtomicU64 = AtomicU64::new(0);

pub(super) struct Film(pub PathBuf);

impl Drop for Film {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

pub(super) fn element(id: u32, body: &[u8]) -> Vec<u8> {
    let bytes = id.to_be_bytes();
    let mut out = bytes[id.leading_zeros() as usize / 8..].to_vec();
    out.extend((1_u64 << 56 | body.len() as u64).to_be_bytes());
    out.extend(body);
    out
}

/// Intact AC-3 frames taken from an encoder-made fixture.
fn frames() -> Vec<&'static [u8]> {
    let data = include_bytes!("../tests/fixtures/ac3/stereo.mka");
    let starts = data.windows(2).enumerate();
    starts
        .filter(|(_, word)| *word == [0x0b, 0x77])
        .map(|(at, _)| &data[at..at + 768])
        .collect()
}

pub(super) struct Plan {
    /// Elements placed before the first cluster.
    pub before: Vec<u8>,
    /// Elements placed after the last one, found through a seek entry.
    pub after: Vec<u8>,
    pub clusters: usize,
    pub picture: usize,
    /// Milliseconds added to every timestamp from the middle on.
    pub gap: u64,
    pub track: Vec<u8>,
}

impl Default for Plan {
    fn default() -> Self {
        Self {
            before: Vec::new(),
            after: Vec::new(),
            clusters: 4,
            picture: 1_000,
            gap: 0,
            track: Vec::new(),
        }
    }
}

const PER_CLUSTER: usize = 10;

impl Plan {
    /// Picture blocks around ten AC-3 frames of exactly 32 ms per cluster.
    fn bytes(&self) -> Vec<u8> {
        let frames = frames();
        let mut audio = [element(0xd7, &[2]), element(0x86, b"A_AC3")].concat();
        audio.extend(&self.track);
        let picture = [element(0xd7, &[1]), element(0x86, b"V_MPEG2")].concat();
        let info = [
            element(0x2a_d7b1, &1_000_000_u32.to_be_bytes()),
            element(
                0x4489,
                &((self.clusters * PER_CLUSTER * 32) as f64).to_be_bytes(),
            ),
            element(0x7ba9, b"Example Concert"),
        ];
        let tracks = [element(0xae, &picture), element(0xae, &audio)].concat();
        let mut segment = [
            element(0x1549_a966, &info.concat()),
            element(0x1654_ae6b, &tracks),
            self.before.clone(),
        ]
        .concat();
        // Imitation cluster headers inside the picture must not attract a seek.
        let mut noise = CLUSTER.to_be_bytes().repeat(self.picture / 4);
        noise.splice(0..0, [0x81, 0, 0, 0]);
        for cluster in 0..self.clusters {
            let gap = if cluster * 2 >= self.clusters {
                self.gap
            } else {
                0
            };
            let time = (cluster * PER_CLUSTER * 32) as u64 + gap;
            let mut body = element(0xe7, &time.to_be_bytes());
            for index in 0..PER_CLUSTER {
                let mut block = vec![0x82];
                block.extend(((index * 32) as i16).to_be_bytes());
                block.push(0x80);
                block.extend(frames[(cluster * PER_CLUSTER + index) % frames.len()]);
                body.extend(element(0xa3, &block));
                if index == PER_CLUSTER / 2 {
                    body.extend(element(0xa3, &noise));
                }
            }
            segment.extend(element(CLUSTER, &body));
        }
        if !self.after.is_empty() {
            let entry = |at: u64| {
                let id = element(0x53ab, &self.after[..4]);
                let at = element(0x53ac, &at.to_be_bytes());
                element(0x114d_9b74, &element(0x4dbb, &[id, at].concat()))
            };
            let at = (entry(0).len() + segment.len()) as u64;
            segment.splice(0..0, entry(at));
            segment.extend(&self.after);
        }
        [element(0x1a45_dfa3, &[]), element(0x1853_8067, &segment)].concat()
    }

    pub fn write(&self) -> Film {
        write(&self.bytes())
    }
}

fn write(data: &[u8]) -> Film {
    let path = std::env::temp_dir().join(format!(
        "aede-ac3-film-{}-{}.mkv",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(&path, data).unwrap();
    Film(path)
}

fn open(film: &Film) -> PcmStreamDecoder {
    PcmStreamDecoder::open(&film.0).unwrap()
}

pub(super) fn read(decoder: &mut PcmStreamDecoder) -> std::result::Result<Vec<f64>, String> {
    let mut all = Vec::new();
    while let Some(chunk) = decoder.next_chunk_f64().map_err(|error| error.0)? {
        all.extend(chunk);
    }
    Ok(all)
}

#[test]
fn sound_beside_a_picture_decodes_completely() {
    let film = Plan::default().write();
    let mut decoder = open(&film);
    assert_eq!((decoder.sample_rate, decoder.channels), (48_000, 2));
    assert_eq!(
        read(&mut decoder).unwrap().len(),
        4 * PER_CLUSTER * 1_536 * 2
    );
}

#[test]
fn seeking_a_large_film_matches_progressive_decoding() {
    let plan = Plan {
        clusters: 90,
        picture: 100_000,
        ..Plan::default()
    };
    let film = plan.write();
    assert!(std::fs::metadata(&film.0).unwrap().len() > NEAR);
    let all = read(&mut open(&film)).unwrap();
    for frame in [0, 1_535, 1_536, 800_000, 1_382_399] {
        let mut decoder = open(&film);
        let reached = decoder.seek_ac3(frame).unwrap().unwrap();
        assert_eq!(reached, frame / 1_536 * 1_536);
        let rest = read(&mut decoder).unwrap();
        assert!(rest == all[reached as usize * 2..], "frame {frame}");
    }
}

#[test]
fn a_seek_that_cannot_be_exact_falls_back_to_progressive_reading() {
    // Half a packet of silence in the middle breaks the frame count.
    let film = Plan {
        gap: 16,
        ..Plan::default()
    }
    .write();
    let all = read(&mut open(&film)).unwrap();
    let mut decoder = open(&film);
    let last = (4 * PER_CLUSTER as u64 - 1) * 1_536;
    assert_eq!(decoder.seek_ac3(last).unwrap(), None);
    assert!(read(&mut decoder).unwrap() == all);

    let film = Plan::default().write();
    let mut decoder = open(&film);
    assert_eq!(decoder.seek_ac3(u64::from(u32::MAX)).unwrap(), None);
    assert!(read(&mut decoder).unwrap() == all);
}

#[test]
fn a_cut_or_damaged_film_is_an_error_not_an_early_end() {
    let data = Plan::default().bytes();
    let film = write(&data[..data.len() - 500]);
    assert!(PcmStreamDecoder::open(&film.0).is_err() || read(&mut open(&film)).is_err());

    let mut damaged = data.clone();
    let last = data
        .windows(2)
        .rposition(|word| word == [0x0b, 0x77])
        .unwrap();
    damaged[last + 400] ^= 1;
    assert!(read(&mut open(&write(&damaged))).is_err());
}

#[test]
fn title_and_tags_come_with_the_track() {
    let tag = [
        element(0x45a3, b"ARTIST"),
        element(0x4487, b"Example Artist"),
    ]
    .concat();
    let tags = element(TAGS, &element(0x7373, &element(0x67c8, &tag)));
    let mut data = Plan::default().bytes();
    // Place the tags directly before the tracks element, inside the segment.
    let tracks = data
        .windows(4)
        .position(|id| id == [0x16, 0x54, 0xae, 0x6b])
        .unwrap();
    data.splice(tracks..tracks, tags.iter().copied());
    let segment = data
        .windows(4)
        .position(|id| id == [0x18, 0x53, 0x80, 0x67])
        .unwrap()
        + 4;
    let size = (data.len() - segment - 8) as u64 | 1 << 56;
    data[segment..segment + 8].copy_from_slice(&size.to_be_bytes());
    let file = write(&data);
    let mut opened = super::open(&File::open(&file.0).unwrap()).unwrap().unwrap();
    assert_eq!(opened.title.as_deref(), Some("Example Concert"));
    let metadata = opened.reader.metadata();
    let tags = metadata.current().unwrap().tags();
    assert_eq!(
        (tags[0].key.as_str(), tags[0].value.to_string().as_str()),
        ("ARTIST", "Example Artist")
    );
}

#[test]
fn trimmed_encoded_or_other_tracks_are_left_to_the_general_reader() {
    for track in [element(0x56aa, &[1]), element(0x6d80, &[])] {
        let film = Plan {
            track,
            ..Plan::default()
        }
        .write();
        let file = File::open(&film.0).unwrap();
        assert!(super::open(&file).unwrap().is_none());
    }
    let flac = include_bytes!("../tests/fixtures/format-parity/stereo-flac.mka");
    let film = write(flac);
    assert!(
        super::open(&File::open(&film.0).unwrap())
            .unwrap()
            .is_none()
    );
}

#[test]
fn altered_structure_never_panics() {
    let data = Plan {
        clusters: 1,
        picture: 40,
        ..Plan::default()
    }
    .bytes();
    for at in 0..400 {
        for value in [0, 0x01, 0x7f, 0xff] {
            let mut altered = data.clone();
            altered[at] = value;
            let film = write(&altered);
            if let Ok(Some(mut opened)) = super::open(&File::open(&film.0).unwrap()) {
                while opened.reader.next_packet().is_ok() {}
            }
        }
    }
}
