use super::*;
use std::path::{Path, PathBuf};
struct Temporary(PathBuf);
impl Temporary {
    fn new(bytes: &[u8]) -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "aede-dff-export-{}-{}.dff",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::write(&path, bytes).unwrap();
        Self(path)
    }
}
impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
fn drain(source: &mut RawSource) -> Vec<u8> {
    let mut result = Vec::new();
    while let Some(block) = source.next_chunk(|| Ok(())).unwrap() {
        result.extend(block.bytes);
    }
    result
}
#[test]
fn exported_tracks_preserve_original_bits_named_channels_lengths_and_byte_ranges() {
    for name in [
        "raw-stereo.iso",
        "raw-stereo-16.iso",
        "dst-stereo.iso",
        "dual-area.iso",
    ] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/sacd")
            .join(name);
        let image = super::super::sacd::Image::open(&path).unwrap();
        for (area, program) in image.areas.iter().enumerate() {
            for (index, track) in program.tracks.iter().enumerate() {
                let selection = Selection {
                    area,
                    track: index,
                    first_frame: track.start_frame,
                    frames: track.frames,
                };
                let mut reader = Reader::new(File::open(&path).unwrap(), selection).unwrap();
                let info = reader.info();
                let mut bytes = Vec::new();
                reader.read_to_end(&mut bytes).unwrap();
                assert_eq!(bytes.len() as u64, reader.len());
                let exported = Temporary::new(&bytes);
                let mut actual = RawSource::open(&exported.0).unwrap();
                assert_eq!(actual.info().container, "DFF");
                assert_eq!(actual.info().samples, info.samples);
                assert_eq!(actual.info().sample_rate, info.sample_rate);
                assert_eq!(actual.info().channel_mask, info.channel_mask);
                assert!(!actual.info().compressed);
                let mut original =
                    RawSource::from_sacd_selection(File::open(&path).unwrap(), selection).unwrap();
                assert_eq!(drain(&mut actual), drain(&mut original));
                for offset in [
                    0,
                    1,
                    27,
                    115,
                    116,
                    117,
                    118,
                    4099,
                    bytes.len() - 5,
                    bytes.len(),
                    bytes.len() + 8,
                ] {
                    reader.seek(SeekFrom::Start(offset as u64)).unwrap();
                    let mut actual = Vec::new();
                    reader.read_to_end(&mut actual).unwrap();
                    assert_eq!(
                        actual,
                        &bytes[offset.min(bytes.len())..],
                        "{name} area={area} track={index} offset={offset}"
                    );
                }
            }
        }
    }
}
#[test]
fn source_mutation_and_stale_selections_cannot_finish_an_export() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/sacd/dst-stereo.iso");
    let image = super::super::sacd::Image::open(&path).unwrap();
    let track = &image.areas[0].tracks[0];
    let selection = Selection {
        area: 0,
        track: 0,
        first_frame: track.start_frame,
        frames: track.frames,
    };
    assert!(
        Reader::new(
            File::open(&path).unwrap(),
            Selection {
                frames: selection.frames + 1,
                ..selection
            }
        )
        .is_err()
    );
    let copy = Temporary::new(&std::fs::read(&path).unwrap());
    let mut reader = Reader::new(File::open(&copy.0).unwrap(), selection).unwrap();
    let mut header = [0; 16];
    reader.read_exact(&mut header).unwrap();
    let file = std::fs::OpenOptions::new()
        .write(true)
        .open(&copy.0)
        .unwrap();
    file.set_len(16).unwrap();
    assert!(reader.read(&mut header).is_err());
    assert!(reader.seek(SeekFrom::Start(0)).is_err());
}

#[test]
fn a_failed_export_seek_permanently_retires_the_reader_even_if_the_stamp_returns() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/sacd/dst-stereo.iso");
    let copy = Temporary::new(&std::fs::read(source).unwrap());
    let image = super::super::sacd::Image::open(&copy.0).unwrap();
    let track = &image.areas[0].tracks[0];
    let selection = Selection {
        area: 0,
        track: 0,
        first_frame: track.start_frame,
        frames: track.frames,
    };
    let modified = std::fs::metadata(&copy.0).unwrap().modified().unwrap();
    let mut reader = Reader::new(File::open(&copy.0).unwrap(), selection).unwrap();
    let mut byte = [0];
    reader.read_exact(&mut byte).unwrap();
    let file = std::fs::OpenOptions::new()
        .write(true)
        .open(&copy.0)
        .unwrap();
    file.set_times(
        std::fs::FileTimes::new().set_modified(modified + std::time::Duration::from_secs(1)),
    )
    .unwrap();
    assert!(reader.seek(SeekFrom::Start(0)).is_err());
    file.set_times(std::fs::FileTimes::new().set_modified(modified))
        .unwrap();
    assert!(
        reader.read(&mut byte).is_err(),
        "a source rejection must not be cleared by restoring its timestamp"
    );
}
