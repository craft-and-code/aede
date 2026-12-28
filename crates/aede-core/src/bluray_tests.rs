use crate::{
    model::EntityKind,
    playback::decoder::FileDecoder,
    scan::{ScanOptions, scan},
    store,
    user::EntityRef,
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

macro_rules! fixture {
    ($name:literal) => {
        include_bytes!(concat!("../../aede-audio/tests/fixtures/bluray/", $name)).as_slice()
    };
}

static NEXT: AtomicU64 = AtomicU64::new(0);

/// A library folder holding one disc with two programmes and a menu.
struct Library(PathBuf);

impl Drop for Library {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Library {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "aede-bluray-library-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let disc = root.join("Example Concert");
        for folder in ["BDMV/PLAYLIST", "BDMV/STREAM", "BDMV/BACKUP/PLAYLIST"] {
            fs::create_dir_all(disc.join(folder)).unwrap();
        }
        for (name, data) in [
            ("BDMV/PLAYLIST/00000.mpls", fixture!("menu.mpls")),
            ("BDMV/PLAYLIST/00001.mpls", fixture!("album.mpls")),
            ("BDMV/PLAYLIST/00002.mpls", fixture!("extra.mpls")),
            ("BDMV/BACKUP/PLAYLIST/00001.mpls", fixture!("album.mpls")),
            ("BDMV/STREAM/00001.m2ts", fixture!("stereo24.m2ts")),
            ("BDMV/STREAM/00002.m2ts", fixture!("stereo24.m2ts")),
            ("cover.jpg", b"picture"),
        ] {
            fs::write(disc.join(name), data).unwrap();
        }
        Self(root)
    }

    fn disc(&self) -> PathBuf {
        self.0.join("Example Concert")
    }

    fn scan(&self, previous: Option<&crate::model::Catalog>) -> crate::model::Catalog {
        let roots = std::slice::from_ref(&self.0);
        let (catalog, report) = scan(roots, previous, &ScanOptions::default(), |_| {}).unwrap();
        assert!(report.failures.is_empty(), "{:?}", report.failures);
        catalog
    }
}

fn expected() -> Vec<f64> {
    fixture!("stereo24.pcm")
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f64::from(i32::from_le_bytes(*b)) / 2_147_483_648.0)
        .collect()
}

fn decode(decoder: &mut FileDecoder, frames: usize) -> Vec<f64> {
    let mut samples = vec![0.0; frames * 2];
    let mut read = 0;
    while read < samples.len() {
        let count = decoder.read_frames(&mut samples[read..]).unwrap() * 2;
        if count == 0 {
            break;
        }
        read += count;
    }
    samples.truncate(read);
    samples
}

#[test]
fn a_disc_becomes_one_album_of_chapters_named_after_its_folder() {
    let library = Library::new();
    let catalog = library.scan(None);
    assert_eq!(catalog.files.len(), 2, "menu and backup are not programmes");
    let [album] = catalog.releases.as_slice() else {
        panic!("expected one album, found {}", catalog.releases.len());
    };
    assert_eq!(album.title, "Example Concert");
    assert_eq!(album.album_artist_id, None, "the disc names no artist");
    let cover = album.cover_path.as_deref().map(Path::new);
    assert_eq!(cover, Some(library.disc().join("cover.jpg").as_path()));

    let tracks: Vec<_> = catalog
        .tracks
        .iter()
        .map(|t| (t.disc_no, t.track_no, t.title.as_str(), t.duration_ms))
        .collect();
    assert_eq!(
        tracks,
        [
            (Some(1), Some(1), "Track 1", Some(25)),
            (Some(1), Some(2), "Track 2", Some(50)),
            (Some(1), Some(3), "Track 3", Some(59_925)),
            (Some(2), Some(1), "Track 1", Some(61_000)),
        ]
    );
    let entry = catalog.image_entry(&catalog.tracks[0]).unwrap();
    assert!(entry.tags.first("title").is_none(), "no invented evidence");
    let properties = &entry.tags.properties;
    assert_eq!(
        (
            properties.sample_rate,
            properties.bit_depth,
            properties.lossless
        ),
        (Some(48_000), Some(24), true)
    );
}

#[test]
fn chapters_survive_storage_and_an_unchanged_rescan() {
    let library = Library::new();
    let catalog = library.scan(None);
    let document = store::to_json(&catalog);
    assert_eq!(document.field_u32("format_version"), Some(5));
    let restored = store::from_json(&document).unwrap();
    assert_eq!(restored.files[0].data_image, catalog.files[0].data_image);

    let mut older = document;
    older.set("format_version", 4u32.into());
    assert!(
        store::from_json(&older).is_err(),
        "older rules lack chapters"
    );

    let rescanned = library.scan(Some(&restored));
    assert_eq!(rescanned.files[0].data_image, catalog.files[0].data_image);
    let reference =
        |c: &crate::model::Catalog, id| EntityRef::of(c, EntityKind::Track, id).unwrap();
    let ids = 0..catalog.tracks.len() as u32;
    let references: std::collections::BTreeSet<_> =
        ids.clone().map(|id| reference(&catalog, id)).collect();
    assert_eq!(references.len(), 4, "every chapter has its own identity");
    assert!(
        ids.into_iter()
            .all(|id| reference(&rescanned, id) == reference(&catalog, id))
    );
}

#[test]
fn a_chapter_plays_and_seeks_inside_its_exact_boundaries() {
    let library = Library::new();
    let catalog = library.scan(None);
    let source = Path::new(&catalog.files[0].path);
    let open = |track: usize| {
        let member = catalog.image_entry(&catalog.tracks[track]).unwrap();
        let member = member.for_playback().unwrap();
        FileDecoder::open_image_member(source, &member, Default::default(), Default::default())
    };
    let expected = expected();
    let mut first = open(0).unwrap();
    assert_eq!((first.sample_rate(), first.channels()), (48_000, 2));
    assert!(decode(&mut first, 5_000) == expected[..1_200 * 2]);
    let mut second = open(1).unwrap();
    assert!(decode(&mut second, 5_000) == expected[1_200 * 2..3_600 * 2]);

    let seek = second.skip_frames_for_playback(1_000, || false).unwrap();
    assert_eq!((seek.frames, seek.reached_eof), (1_000, false));
    assert!(decode(&mut second, 5_000) == expected[2_200 * 2..3_600 * 2]);
    let past = second.skip_frames_for_playback(9_999, || false).unwrap();
    assert_eq!((past.frames, past.reached_eof), (2_400, true));

    let clip = library.disc().join("BDMV/STREAM/00001.m2ts");
    fs::write(clip, &fixture!("stereo24.m2ts")[192..]).unwrap();
    assert!(open(0).is_err(), "a replaced clip needs a new scan");
}

#[test]
fn a_programme_without_supported_audio_is_reported_not_hidden() {
    let library = Library::new();
    let playlist = library.disc().join("BDMV/PLAYLIST/00001.mpls");
    let mut data = fixture!("album.mpls").to_vec();
    let coding = data.windows(5).position(|w| w == b"\x80\x31eng").unwrap();
    data[coding] = 0x86;
    fs::write(&playlist, data).unwrap();
    let roots = std::slice::from_ref(&library.0);
    let (catalog, report) = scan(roots, None, &ScanOptions::default(), |_| {}).unwrap();
    assert_eq!(catalog.files.len(), 1);
    let [(path, reason)] = report.failures.as_slice() else {
        panic!("expected one failure, found {:?}", report.failures);
    };
    assert_eq!(Path::new(path), playlist);
    assert!(reason.contains("DTS-HD"), "{reason}");
}

#[test]
fn a_disc_weighs_its_clips_and_not_its_small_playlist() {
    let library = Library::new();
    let catalog = library.scan(None);
    let clip = fixture!("stereo24.m2ts").len() as u64;
    let release = &catalog.releases[0];
    let programmes: std::collections::BTreeSet<_> = release
        .track_ids
        .iter()
        .map(|&id| catalog.track(id).unwrap().file_id)
        .collect();
    let mut expected = 0;
    for &id in &programmes {
        let file = catalog.file(id).unwrap();
        // The scanned size still identifies the playlist for change detection.
        assert_eq!(file.size, fs::metadata(&file.path).unwrap().len());
        assert!(file.source_bytes() >= clip, "{}", file.path);
        expected += file.source_bytes();
    }
    assert_eq!(
        catalog.release_source_bytes(release.id, None),
        Some(expected)
    );
    let totals = crate::stats::compute(&catalog);
    assert_eq!(totals.total_bytes, expected);
    assert_eq!(
        totals.by_codec.iter().map(|row| row.bytes).sum::<u64>(),
        expected
    );
}

#[test]
fn entered_names_shape_the_album_and_leave_the_disc_reading_intact() {
    use crate::disc_names::{DiscName, set};
    let library = Library::new();
    let plain = library.scan(None);
    let keys: Vec<_> = plain
        .tracks
        .iter()
        .map(|track| track.source_key(&plain.file(track.file_id).unwrap().path))
        .collect();
    let mut personal = crate::user::UserData::default();
    for (at, key) in keys.iter().enumerate() {
        assert!(set(
            &mut personal,
            DiscName {
                track: key.clone(),
                title: (at == 0).then(|| "Overture".into()),
                artist: Some("Northern Ensemble".into()),
                album: Some("Evening Concert".into()),
                year: Some("1998".into()),
            }
        ));
    }
    let personal = crate::user::from_json(&crate::user::to_json(&personal)).unwrap();
    let rescan = |previous: &crate::model::Catalog, names: &[DiscName]| {
        let options = ScanOptions {
            disc_names: names.to_vec(),
            ..Default::default()
        };
        scan(
            std::slice::from_ref(&library.0),
            Some(previous),
            &options,
            |_| {},
        )
        .unwrap()
        .0
    };
    let named = rescan(&plain, &personal.disc_names);
    assert_eq!(named.tracks[0].title, "Overture");
    assert_eq!(named.tracks[1].title, plain.tracks[1].title);
    assert_eq!(named.releases.len(), 1);
    assert_eq!(named.releases[0].title, "Evening Concert");
    assert_eq!(named.releases[0].year, Some(1998));
    let artist = named.releases[0].album_artist_id.unwrap();
    assert_eq!(named.artist(artist).unwrap().name, "Northern Ensemble");
    assert_eq!(named.releases[0].cover_path, plain.releases[0].cover_path);
    assert_eq!(
        named.files[0].data_image, plain.files[0].data_image,
        "what the disc says is kept apart"
    );
    let missing = |catalog: &crate::model::Catalog, kind| {
        crate::doctor::diagnose(catalog, &Default::default())
            .iter()
            .filter(|issue| issue.kind == kind)
            .count()
    };
    use crate::doctor::IssueKind::{MissingArtist, MissingTitle};
    assert_eq!(missing(&plain, MissingTitle), keys.len());
    assert_eq!(missing(&named, MissingTitle), keys.len() - 1);
    assert_eq!(missing(&named, MissingArtist), 0);
    let reference = |c: &crate::model::Catalog| EntityRef::of(c, EntityKind::Track, 0).unwrap();
    assert_eq!(reference(&named), reference(&plain), "notes stay attached");

    let restored = rescan(&named, &[]);
    assert_eq!(restored.tracks[0].title, plain.tracks[0].title);
    assert_eq!(restored.releases[0].title, plain.releases[0].title);
    assert_eq!(restored.releases[0].year, plain.releases[0].year);
}
