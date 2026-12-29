use crate::decode::{Chapters, PcmStreamDecoder, film_chapters};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

/// Eleven seconds of mono AC-3, with a chapter track and the same list in Nero's notation.
const FILM: &[u8] = include_bytes!("../../aede-core/tests/fixtures/film/concert.mp4");
static NEXT: AtomicU64 = AtomicU64::new(0);

struct Film(PathBuf);
impl Drop for Film {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
impl Film {
    fn new(data: &[u8]) -> Self {
        let path = std::env::temp_dir().join(format!(
            "aede-mp4-chapters-{}-{}.m4v",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::write(&path, data).unwrap();
        Self(path)
    }
    fn chapters(&self) -> std::io::Result<Option<Chapters>> {
        film_chapters(&self.0)
    }
}

fn places(data: &[u8], name: &[u8]) -> Vec<usize> {
    let windows = data.windows(name.len()).enumerate();
    windows
        .filter(|(_, found)| *found == name)
        .map(|(at, _)| at)
        .collect()
}
fn hide(data: &mut [u8], name: &[u8; 4]) {
    for at in places(data, name) {
        data[at..at + 4].copy_from_slice(b"free");
    }
}
fn rows(film: Chapters) -> Vec<(u64, u64, Option<String>)> {
    assert_eq!(film.sample_rate, 48_000);
    let rows = film.chapters.into_iter();
    rows.map(|row| (row.start, row.end, row.title)).collect()
}
fn expected() -> [(u64, u64, Option<String>); 3] {
    [
        (0, 2_083 * 48, Some("First Song".into())),
        (2_083 * 48, 4_501 * 48, Some("Zażółć".into())),
        (4_501 * 48, 344 * 1_536, Some("Chapter 03".into())),
    ]
}
fn read(decoder: &mut PcmStreamDecoder) -> Vec<f64> {
    let mut all = Vec::new();
    while let Some(chunk) = decoder.next_chunk_f64().unwrap() {
        all.extend(chunk);
    }
    all
}

#[test]
fn both_notations_give_the_same_songs() {
    let film = Film::new(FILM).chapters().unwrap().unwrap();
    assert_eq!(rows(film), expected());

    let mut listed = FILM.to_vec();
    hide(&mut listed, b"tref");
    let film = Film::new(&listed).chapters().unwrap().unwrap();
    assert_eq!(rows(film), expected(), "the short list remains");

    hide(&mut listed, b"chpl");
    let film = Film::new(&listed).chapters().unwrap().unwrap();
    assert!(film.chapters.is_empty());
}

#[test]
fn an_edit_moves_the_titles_and_not_their_order() {
    let mut data = FILM.to_vec();
    // The last edit list belongs to the titles: skip 80 ms, as some encoders write.
    let at = *places(&data, b"elst").last().unwrap() + 4 + 12;
    data[at..at + 4].copy_from_slice(&7_200_u32.to_be_bytes());
    let film = Film::new(&data).chapters().unwrap().unwrap();
    let starts: Vec<_> = film.chapters.iter().map(|row| row.start).collect();
    assert_eq!(starts, [0, 2_003 * 48, 4_421 * 48]);
}

#[test]
fn chapters_joined_after_exact_seeks_equal_the_whole_film() {
    let film = Film::new(FILM);
    let whole = read(&mut PcmStreamDecoder::open(&film.0).unwrap());
    // The fixture's second sound track lasts one second, which must not stop a seek.
    assert_eq!(whole.len(), 344 * 1_536);
    let mut joined: Vec<f64> = Vec::new();
    for (start, end, _) in expected() {
        let mut decoder = PcmStreamDecoder::open(&film.0).unwrap();
        let reached = decoder.seek_ac3(start).unwrap().unwrap();
        assert!(
            start - reached < 1_536,
            "{start} was reached from {reached}"
        );
        let rest = read(&mut decoder);
        joined.extend(&rest[(start - reached) as usize..(end - reached) as usize]);
    }
    assert!(joined == whole);
    let mut decoder = PcmStreamDecoder::open(&film.0).unwrap();
    assert_eq!(decoder.seek_ac3(344 * 1_536).unwrap(), None);
    assert!(
        read(&mut decoder) == whole,
        "a refused seek starts from the beginning"
    );
}

#[test]
fn damaged_descriptions_never_panic() {
    let header = *places(FILM, b"moov").first().unwrap();
    for at in header..FILM.len() {
        let mut data = FILM.to_vec();
        data[at] ^= 0xff;
        let _ = Film::new(&data).chapters();
    }
    for length in (header..FILM.len()).step_by(7) {
        let _ = Film::new(&FILM[..length]).chapters();
    }
}
