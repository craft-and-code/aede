use super::*;
use crate::{
    data_image,
    model::{Catalog, EntityKind},
    playback::decoder::FileDecoder,
    scan::{ScanOptions, ScanReport, scan},
    user::EntityRef,
};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Library(PathBuf);
impl Drop for Library {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
impl Library {
    fn new(films: &[&str]) -> Self {
        let folder = std::env::temp_dir().join(format!(
            "aede-films-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&folder).unwrap();
        let library = Self(folder.canonicalize().unwrap());
        for film in films {
            let data = if film.ends_with(".mkv") { FILM } else { MP4 };
            std::fs::write(library.0.join(film), data).unwrap();
        }
        library
    }
    fn film(&self, name: &str) -> String {
        self.0.join(name).to_str().unwrap().into()
    }
    fn scan(&self, previous: Option<&Catalog>, chosen: &[String]) -> (Catalog, ScanReport) {
        let options = ScanOptions {
            split_films: chosen.to_vec(),
            ..Default::default()
        };
        scan(std::slice::from_ref(&self.0), previous, &options, |_| {}).unwrap()
    }
}
const FILM: &[u8] = include_bytes!("../../aede-audio/tests/fixtures/film/concert.mkv");
/// The same concert with the same marks; the second title is not plain ASCII.
const MP4: &[u8] = include_bytes!("../../aede-audio/tests/fixtures/film/concert.mp4");

fn reference(catalog: &Catalog, track: u32) -> EntityRef {
    EntityRef::of(catalog, EntityKind::Track, track).unwrap()
}
fn frames(decoder: &mut FileDecoder) -> Vec<f64> {
    let mut buffer = vec![0.0; 4_096 * usize::from(decoder.channels())];
    let mut all = Vec::new();
    loop {
        let count = decoder.read_frames(&mut buffer).unwrap();
        if count == 0 {
            return all;
        }
        all.extend(&buffer[..count * usize::from(decoder.channels())]);
    }
}
fn open(catalog: &Catalog, track: u32) -> Result<FileDecoder, String> {
    let track = catalog.track(track).unwrap();
    let file = catalog.file(track.file_id).unwrap();
    FileDecoder::open_image_member(
        Path::new(&file.path),
        catalog.image_entry(track).unwrap(),
        Default::default(),
        Default::default(),
    )
    .map_err(|error| error.to_string())
}

#[test]
fn a_film_is_divided_only_when_asked_and_returns_under_its_own_identity() {
    let library = Library::new(&["concert.mkv"]);
    let chosen = [library.film("concert.mkv")];
    let (whole, _) = library.scan(None, &[]);
    assert_eq!(whole.tracks.len(), 1);
    assert_eq!(count(&whole.files[0]).unwrap(), Some((3, 2)));

    let (split, report) = library.scan(Some(&whole), &chosen);
    assert!(report.failures.is_empty(), "{:?}", report.failures);
    let titles: Vec<_> = split.tracks.iter().map(|row| row.title.as_str()).collect();
    assert_eq!(titles, ["First Song", "Second Song", "Track 3"]);
    let numbers: Vec<_> = split.tracks.iter().map(|row| row.track_no).collect();
    assert_eq!(numbers, [Some(1), Some(2), Some(3)]);
    assert_eq!(split.tracks[0].duration_ms, Some(2_083));
    assert_eq!(split.files.len(), 1);
    assert!(is_split(&split.files[0]) && !is_split(&whole.files[0]));
    assert_eq!(split.releases.len(), 1);
    assert_eq!(split.releases[0].title, "concert");
    let artist = split.releases[0].album_artist_id.unwrap();
    assert_eq!(split.artist(artist).unwrap().name, "Example Artist");
    assert_eq!(
        reference(&whole, 0).resolve(&split),
        None,
        "statements about the long track must not move to a chapter"
    );

    let (again, _) = library.scan(Some(&split), &chosen);
    assert_eq!(again.files[0].data_image, split.files[0].data_image);
    assert_eq!(reference(&again, 1), reference(&split, 1));

    let (back, _) = library.scan(Some(&again), &[]);
    assert_eq!(back.tracks.len(), 1);
    assert_eq!(reference(&back, 0), reference(&whole, 0));
    assert_eq!(back.tracks[0].title, whole.tracks[0].title);
    assert_eq!(back.files[0].tags, whole.files[0].tags);
}

#[test]
fn an_offline_film_can_return_to_one_track_without_leaving_a_format_six_catalogue() {
    let library = Library::new(&["concert.mkv"]);
    let film = library.film("concert.mkv");
    let (whole, _) = library.scan(None, &[]);
    let (divided, _) = library.scan(Some(&whole), std::slice::from_ref(&film));
    std::fs::remove_file(film).unwrap();
    let options = ScanOptions {
        unavailable_roots: vec![library.0.clone()],
        ..ScanOptions::default()
    };
    let (restored, report) = scan(
        std::slice::from_ref(&library.0),
        Some(&divided),
        &options,
        |_| {},
    )
    .unwrap();
    assert_eq!(report.preserved, 1);
    assert_eq!(restored.tracks.len(), 1);
    assert_eq!(reference(&restored, 0), reference(&whole, 0));
    assert_eq!(
        crate::store::to_json(&restored).field_u32("format_version"),
        Some(3)
    );
}

#[test]
fn chapters_play_seamlessly_and_seek_inside_themselves() {
    let library = Library::new(&["concert.mkv"]);
    let (catalog, _) = library.scan(None, &[library.film("concert.mkv")]);
    let film = library.film("concert.mkv");
    let whole = frames(&mut FileDecoder::open(Path::new(&film)).unwrap());
    let parts: Vec<_> = (0..3)
        .map(|track| frames(&mut open(&catalog, track).unwrap()))
        .collect();
    assert_eq!(parts[0].len(), 2_083 * 48);
    let joined = parts.concat();
    assert_eq!(joined[..], whole[..joined.len()]);
    // The container rounds the end of the film to its own clock.
    assert!(whole.len() - joined.len() < 2 * 1_536, "{}", whole.len());

    let mut decoder = open(&catalog, 1).unwrap();
    let mut first = vec![0.0; 100];
    decoder.read_frames(&mut first).unwrap();
    let reached = decoder.skip_frames_for_playback(12_345, || false).unwrap();
    assert_eq!((reached.frames, reached.reached_eof), (12_345, false));
    assert_eq!(frames(&mut decoder)[..], parts[1][12_345..]);
}

#[test]
fn a_changed_film_or_a_forged_interval_is_refused() {
    let library = Library::new(&["concert.mkv"]);
    let film = library.film("concert.mkv");
    let (catalog, _) = library.scan(None, std::slice::from_ref(&film));
    let entry = catalog.image_entry(catalog.track(1).unwrap()).unwrap();
    entry.validate_timed_source(Path::new(&film)).unwrap();
    let mut forged = entry.clone();
    forged.chapter.as_mut().unwrap().end += 1;
    assert!(forged.validate_timed_source(Path::new(&film)).is_err());
    std::fs::write(&film, [FILM, &[0]].concat()).unwrap();
    assert!(entry.validate_timed_source(Path::new(&film)).is_err());
    assert!(open(&catalog, 1).is_err());
}

#[test]
fn mp4_and_m4v_films_are_divided_like_matroska_ones() {
    for (name, second) in [("concert.mp4", "Zażółć"), ("concert.m4v", "Zażółć")] {
        let library = Library::new(&[name]);
        let film = library.film(name);
        let (whole, _) = library.scan(None, &[]);
        assert_eq!(whole.tracks.len(), 1, "{name}");
        // The film also has a stereo track after the one that plays.
        assert_eq!(whole.files[0].properties.channels, Some(1), "{name}");
        assert_eq!(count(&whole.files[0]).unwrap(), Some((3, 2)));
        let (split, report) = library.scan(Some(&whole), std::slice::from_ref(&film));
        assert!(report.failures.is_empty(), "{:?}", report.failures);
        let titles: Vec<_> = split.tracks.iter().map(|row| row.title.as_str()).collect();
        assert_eq!(titles, ["First Song", second, "Track 3"]);

        let stored = crate::store::to_json(&split);
        assert_eq!(stored.field_u32("format_version"), Some(6));
        let restored = crate::store::from_json(&stored).unwrap();
        assert_eq!(restored.files[0].data_image, split.files[0].data_image);

        let sound = frames(&mut FileDecoder::open(Path::new(&film)).unwrap());
        let parts = (0..3).map(|track| frames(&mut open(&restored, track).unwrap()));
        assert!(parts.collect::<Vec<_>>().concat() == sound, "{name}");

        let (back, _) = library.scan(Some(&split), &[]);
        assert_eq!(reference(&back, 0), reference(&whole, 0));
    }
}

#[test]
fn a_divided_film_survives_storage_and_names_the_version_that_reads_it() {
    let library = Library::new(&["concert.mkv"]);
    let version = |catalog: &Catalog| {
        crate::store::to_json(catalog)
            .field_u32("format_version")
            .unwrap()
    };
    let (whole, _) = library.scan(None, &[]);
    assert_eq!(version(&whole), 3, "older releases still read this library");
    let (split, _) = library.scan(None, &[library.film("concert.mkv")]);
    let stored = crate::store::to_json(&split);
    assert_eq!(version(&split), 6);
    let restored = crate::store::from_json(&stored).unwrap();
    assert_eq!(restored.files[0].data_image, split.files[0].data_image);
    assert_eq!(restored.tracks.len(), split.tracks.len());
    assert_eq!(reference(&restored, 2), reference(&split, 2));
}

#[test]
fn films_of_one_concert_become_its_discs() {
    let library = Library::new(&["A1_t00.mkv", "A2_t01.mkv"]);
    let chosen = [library.film("A1_t00.mkv"), library.film("A2_t01.mkv")];
    let (one, _) = library.scan(None, &chosen[..1]);
    assert!(one.tracks.iter().any(|track| track.disc_no.is_none()));
    let (both, _) = library.scan(Some(&one), &chosen);
    assert_eq!(both.releases.len(), 1);
    assert_eq!(both.releases[0].title, "Example Concert");
    let discs: Vec<_> = both.tracks.iter().map(|row| row.disc_no).collect();
    assert_eq!(discs, [1, 1, 1, 2, 2, 2].map(Some));
}

#[test]
fn a_film_that_lost_its_chapters_stays_one_track_and_says_so() {
    let library = Library::new(&[]);
    let film = library.film("concert.mkv");
    let mut plain = FILM.to_vec();
    // Hide the chapters behind an element readers skip.
    let at = plain
        .windows(4)
        .rposition(|id| id == [0x10, 0x43, 0xa7, 0x70])
        .unwrap();
    let first = plain
        .windows(4)
        .position(|id| id == [0x10, 0x43, 0xa7, 0x70])
        .unwrap();
    for at in [at, first] {
        plain[at..at + 4].copy_from_slice(&[0x19, 0x41, 0xa4, 0x69]);
    }
    std::fs::write(&film, plain).unwrap();
    let (catalog, report) = library.scan(None, std::slice::from_ref(&film));
    assert_eq!(catalog.tracks.len(), 1);
    assert_eq!(count(&catalog.files[0]).unwrap(), None);
    assert_eq!(report.failures.len(), 1, "{:?}", report.failures);
    assert!(report.failures[0].1.contains("no chapters"));
}

#[test]
fn choices_are_shared_by_the_installation_and_stored_once() {
    let mut data = crate::user::UserData::default();
    assert!(set(&mut data.split_films, "/music/film.mkv", true));
    assert!(!set(&mut data.split_films, "/music/film.mkv", true));
    let stored = crate::user::to_json(&data);
    let restored = crate::user::from_json(&stored).unwrap();
    assert_eq!(restored.split_films, data.split_films);
    let exported = crate::account_backup::for_owner(&restored, crate::user::LOCAL_USER);
    assert!(
        exported.split_films.is_empty(),
        "a path is not personal data"
    );
    assert!(set(&mut data.split_films, "/music/film.mkv", false));
    assert!(data.split_films.is_empty());
    for rows in [r#"["a","a"]"#, r#"[""]"#, "[1]", "{}"] {
        let value = crate::json::parse(&format!(r#"{{"split_films":{rows}}}"#)).unwrap();
        assert!(read(&value).is_err(), "{rows}");
    }
}

#[test]
fn entered_names_reach_the_chapters_of_a_film() {
    let library = Library::new(&["concert.mkv"]);
    let chosen = [library.film("concert.mkv")];
    let key = data_image::key(&chosen[0], "chapter-003");
    let options = ScanOptions {
        split_films: chosen.to_vec(),
        disc_names: vec![crate::disc_names::DiscName {
            track: key,
            title: Some("Encore".into()),
            ..Default::default()
        }],
        ..Default::default()
    };
    let roots = std::slice::from_ref(&library.0);
    let (catalog, _) = scan(roots, None, &options, |_| {}).unwrap();
    assert_eq!(catalog.tracks[2].title, "Encore");
    assert!(crate::disc_names::accepts(&catalog, &catalog.tracks[2]));
}
