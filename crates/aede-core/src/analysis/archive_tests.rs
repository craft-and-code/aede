use super::*;
use crate::analysis::{FileAnalysis, parse_report};
use crate::model::{AudioFile, Release, Track};

struct Fixture {
    root: PathBuf,
    catalog: Catalog,
}
impl Fixture {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let serial = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "aede-archive-{}-{}-{serial}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let mut catalog = Catalog {
            roots: vec![root.to_string_lossy().into_owned()],
            ..Default::default()
        };
        for id in 0..2 {
            let folder = root.join("Artist").join(format!("Album{id}"));
            std::fs::create_dir_all(&folder).unwrap();
            let path = folder.join(format!("{id}.flac"));
            std::fs::write(&path, b"audio").unwrap();
            catalog.files.push(AudioFile {
                id,
                path: path.to_string_lossy().into_owned(),
                size: 5,
                mtime: 2,
                ..Default::default()
            });
            catalog.tracks.push(Track {
                id,
                file_id: id,
                release_id: Some(id),
                ..Default::default()
            });
            catalog.releases.push(Release {
                id,
                folder: folder.to_string_lossy().into_owned(),
                album_artist_id: Some(0),
                track_ids: vec![id],
                ..Default::default()
            });
        }
        Self { root, catalog }
    }
    fn document(&self, count: usize) -> String {
        serde_json::json!({"format":"flaccompagnon-report","version":1,"report":{"root":self.root.join("untrusted"),"files":self.catalog.files.iter().take(count).map(|file|serde_json::json!({"path":file.path,"size_bytes":5,"modified_unix":2,"future_measurement":{"kept":true}})).collect::<Vec<_>>()}}).to_string()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn single_album_and_multiple_album_imports_keep_exact_documents_at_the_right_level() {
    for (count, image_member) in [(1, false), (2, false), (1, true)] {
        let mut f = Fixture::new();
        if image_member {
            f.catalog.tracks[0].image_member = Some("disc/track.flac".into());
        }
        let document = f.document(count);
        let saved = plan(&f.catalog, &parse_report(&document).unwrap(), 0)
            .unwrap()
            .save(&document)
            .unwrap()
            .unwrap();
        let expected = if count == 1 {
            f.root.join("Artist/Album0")
        } else {
            f.root.join("Artist")
        }
        .canonicalize()
        .unwrap();
        assert_eq!(saved.parent(), Some(expected.as_path()));
        assert_eq!(std::fs::read_to_string(&saved).unwrap(), document);
        assert_eq!(
            parse_report(&std::fs::read_to_string(saved).unwrap())
                .unwrap()
                .files
                .len(),
            count
        );
    }
}
#[test]
fn existing_group_album_and_disc_reports_prevent_duplicate_copies_without_replacement() {
    for folder in [
        "Artist",
        "Artist/Album0",
        "Artist/Album1",
        "Artist/Album0/CD1",
    ] {
        let mut f = Fixture::new();
        let directory = f.root.join(folder);
        std::fs::create_dir_all(&directory).unwrap();
        if folder.ends_with("CD1") {
            f.catalog.files[0].path = directory.join("0.flac").to_string_lossy().into_owned();
        }
        let document = f.document(1);
        let existing = directory.join("existing.json");
        std::fs::write(&existing, &document).unwrap();
        assert!(
            plan(&f.catalog, &parse_report(&document).unwrap(), 0)
                .unwrap()
                .save(&document)
                .unwrap()
                .is_none()
        );
        assert_eq!(std::fs::read_to_string(existing).unwrap(), document);
    }
}

#[test]
fn an_album_whose_folder_is_gone_has_no_report_and_accepts_none() {
    let f = Fixture::new();
    std::fs::rename(f.root.join("Artist/Album0"), f.root.join("Moved album")).unwrap();

    assert!(!has_report(&f.catalog, 0).unwrap());
    let document = f.document(1);
    assert!(plan(&f.catalog, &parse_report(&document).unwrap(), 0).is_err());
}

#[test]
fn a_missing_sibling_album_does_not_block_status_or_archival_for_the_selected_album() {
    let f = Fixture::new();
    let sibling = f.root.join("Artist/Album1");
    std::fs::rename(&sibling, f.root.join("Moved album")).unwrap();

    assert!(!has_report(&f.catalog, 0).unwrap());
    let document = f.document(1);
    let saved = plan(&f.catalog, &parse_report(&document).unwrap(), 0)
        .unwrap()
        .save(&document)
        .unwrap()
        .unwrap();
    assert_eq!(std::fs::read_to_string(saved).unwrap(), document);
    assert!(has_report(&f.catalog, 0).unwrap());
    assert!(!sibling.exists());
    assert!(plan(&f.catalog, &parse_report(&f.document(2)).unwrap(), 0).is_err());
}

#[test]
fn excluded_folders_cannot_supply_covering_reports_or_receive_archives() {
    let mut f = Fixture::new();
    let document = f.document(1);
    let report = parse_report(&document).unwrap();
    let excluded = f.root.join("Artist/Album1");
    let existing = excluded.join("existing.json");
    std::fs::write(&existing, &document).unwrap();
    f.catalog.excluded.push(excluded.to_str().unwrap().into());

    assert!(!has_report(&f.catalog, 0).unwrap());
    let saved = plan(&f.catalog, &report, 0)
        .unwrap()
        .save(&document)
        .unwrap()
        .unwrap();
    assert_eq!(std::fs::read_to_string(saved).unwrap(), document);
    assert_eq!(std::fs::read_to_string(existing).unwrap(), document);

    let selected = f.root.join("Artist/Album0");
    f.catalog.excluded.push(selected.to_str().unwrap().into());
    assert!(has_report(&f.catalog, 0).is_err());
    assert!(plan(&f.catalog, &report, 0).is_err());
}

#[test]
fn explicitly_excluded_reports_neither_count_as_coverage_nor_receive_a_new_archive() {
    let mut f = Fixture::new();
    let album = f.root.join("Artist/Album0");
    let excluded_report = album.join("existing.json");
    let excluded_destination = album.join(NAME);
    let document = f.document(1);
    std::fs::write(&excluded_report, &document).unwrap();
    f.catalog.excluded.extend(
        [&excluded_report, &excluded_destination]
            .into_iter()
            .map(|path| path.to_str().unwrap().to_owned()),
    );

    assert!(!has_report(&f.catalog, 0).unwrap());
    let saved = plan(&f.catalog, &parse_report(&document).unwrap(), 0)
        .unwrap()
        .save(&document)
        .unwrap()
        .unwrap();
    assert_eq!(
        saved,
        album
            .canonicalize()
            .unwrap()
            .join("FlacCompagnon-import-2.json")
    );
    assert!(has_report(&f.catalog, 0).unwrap());
    assert!(!excluded_destination.exists());
    assert_eq!(std::fs::read_to_string(excluded_report).unwrap(), document);
    assert_eq!(std::fs::read_to_string(saved).unwrap(), document);
}
#[test]
fn unrelated_json_is_preserved_and_colliding_targets_are_never_overwritten() {
    let f = Fixture::new();
    let target = f.root.join("Artist/Album0").join(NAME);
    std::fs::write(&target, "unrelated document").unwrap();
    let text = f.document(1);
    assert!(
        plan(&f.catalog, &parse_report(&text).unwrap(), 0)
            .unwrap()
            .save(&text)
            .is_err()
    );
    assert_eq!(
        std::fs::read_to_string(target).unwrap(),
        "unrelated document"
    );
}
#[test]
fn unknown_stale_foreign_and_unrelated_artist_selections_cannot_choose_archive_paths() {
    let mut f = Fixture::new();
    let text = f.document(1);
    let mut report = parse_report(&text).unwrap();
    assert!(plan(&f.catalog, &report, 1).is_err());
    report.files[0].size_bytes += 1;
    assert!(plan(&f.catalog, &report, 0).is_err());
    report.files[0] = FileAnalysis {
        path: "/unknown/track.flac".into(),
        ..Default::default()
    };
    assert!(plan(&f.catalog, &report, 0).is_err());
    f.catalog.releases[1].album_artist_id = Some(1);
    assert!(plan(&f.catalog, &parse_report(&f.document(2)).unwrap(), 0).is_err());
    assert!(!f.root.join("untrusted").exists());
}

#[test]
fn one_physical_file_can_cover_several_tracks_of_one_album_only() {
    let mut f = Fixture::new();
    f.catalog.tracks.push(Track {
        id: 2,
        file_id: 0,
        release_id: Some(0),
        ..Default::default()
    });
    f.catalog.releases[0].track_ids.push(2);
    let report = parse_report(&f.document(1)).unwrap();
    assert!(plan(&f.catalog, &report, 0).is_ok());

    f.catalog.tracks[2].release_id = Some(1);
    f.catalog.releases[0].track_ids.retain(|&id| id != 2);
    f.catalog.releases[1].track_ids.push(2);
    assert_eq!(
        plan(&f.catalog, &report, 0).err().as_deref(),
        Some("Report file has no unambiguous album destination.")
    );
}

#[test]
fn copying_an_undated_report_does_not_turn_it_into_a_newer_measurement_on_rescan() {
    let f = Fixture::new();
    let document = f.document(1);
    let report = parse_report(&document).unwrap();
    assert!(!has_report(&f.catalog, 0).unwrap());
    assert_eq!(report.files[0].result_at_ns, 0);
    let saved = plan(&f.catalog, &report, 0)
        .unwrap()
        .save(&document)
        .unwrap()
        .unwrap();
    assert!(has_report(&f.catalog, 0).unwrap());
    let read = crate::analysis::read_report(&saved).unwrap();
    assert_eq!(
        read.files[0].result_at_ns, 0,
        "a new copy is not a new measurement"
    );
    let mut catalog = f.catalog.clone();
    let mut newer = report.files[0].clone();
    newer.result_at_ns = 42;
    crate::analysis::merge_into(&mut catalog, read.files, 1);
    // A genuinely dated measurement must not be blocked by this copy's date.
    assert_eq!(
        crate::analysis::merge_into(&mut catalog, vec![newer], 2).older,
        0
    );
    assert_eq!(catalog.analyses[0].result_at_ns, 42);
}

#[test]
fn an_album_watched_directly_still_reuses_a_report_in_its_disc_folder() {
    let mut f = Fixture::new();
    let album = PathBuf::from(&f.catalog.releases[0].folder);
    f.catalog.roots = vec![album.to_string_lossy().into_owned()];
    let disc = album.join("CD1");
    std::fs::create_dir_all(&disc).unwrap();
    f.catalog.files[0].path = disc.join("0.flac").to_string_lossy().into_owned();
    let document = f.document(1);
    std::fs::write(disc.join("existing.json"), &document).unwrap();
    assert!(
        plan(&f.catalog, &parse_report(&document).unwrap(), 0)
            .unwrap()
            .save(&document)
            .unwrap()
            .is_none()
    );
}

#[test]
fn only_reports_covering_current_selected_album_files_disable_import() {
    let mut f = Fixture::new();
    f.catalog.releases[1].album_artist_id = Some(1);
    let unrelated = f.root.join("Artist/Album1/existing.json");
    let document = serde_json::json!({"format":"flaccompagnon-report","version":1,"report":{"files":[{"path":f.catalog.files[1].path,"size_bytes":5,"modified_unix":2}]}});
    std::fs::write(&unrelated, document.to_string()).unwrap();
    assert!(!has_report(&f.catalog, 0).unwrap());
    assert!(has_report(&f.catalog, 1).unwrap());

    let selected = f.root.join("Artist/Album0/existing.json");
    std::fs::write(&selected, f.document(1)).unwrap();
    assert!(has_report(&f.catalog, 0).unwrap());

    let next = f.root.join("Artist/Album0/2.flac");
    std::fs::write(&next, b"audio").unwrap();
    f.catalog.files.push(AudioFile {
        id: 2,
        path: next.to_string_lossy().into_owned(),
        size: 5,
        mtime: 2,
        ..Default::default()
    });
    f.catalog.tracks.push(Track {
        id: 2,
        file_id: 2,
        release_id: Some(0),
        ..Default::default()
    });
    f.catalog.releases[0].track_ids.push(2);
    assert!(!has_report(&f.catalog, 0).unwrap());
}

#[test]
fn a_truncated_archive_is_preserved_and_does_not_block_a_new_copy() {
    let f = Fixture::new();
    let destination = f.root.join("Artist/Album0").join(NAME);
    let partial = r#"{"format":"flaccompagnon-report","#;
    std::fs::write(&destination, partial).unwrap();
    assert!(!has_report(&f.catalog, 0).unwrap());
    let document = f.document(1);
    let copy = plan(&f.catalog, &parse_report(&document).unwrap(), 0)
        .unwrap()
        .save(&document)
        .unwrap()
        .unwrap();
    assert_ne!(copy, destination);
    assert_eq!(std::fs::read_to_string(destination).unwrap(), partial);
    assert_eq!(std::fs::read_to_string(copy).unwrap(), document);
    assert!(has_report(&f.catalog, 0).unwrap());
}

#[test]
fn repeating_the_same_upload_does_not_duplicate_a_report_with_old_paths() {
    let f = Fixture::new();
    let document = f
        .document(1)
        .replace(&f.catalog.files[0].path, "/old/0.flac");
    let report = parse_report(&document).unwrap();
    let archive = plan(&f.catalog, &report, 0).unwrap();
    assert!(archive.save(&document).unwrap().is_some());
    assert!(archive.save(&document).unwrap().is_none());
}

#[test]
fn missing_album_status_still_rejects_exclusions_and_unwatched_paths() {
    let mut f = Fixture::new();
    let album = f.root.join("Artist/Album0");
    std::fs::rename(&album, f.root.join("Moved album")).unwrap();
    f.catalog
        .excluded
        .push(album.to_string_lossy().into_owned());
    assert!(has_report(&f.catalog, 0).is_err());
    f.catalog.excluded.clear();
    f.catalog.roots = vec![f.root.join("Artist/Album1").to_string_lossy().into_owned()];
    assert!(has_report(&f.catalog, 0).is_err());
}
