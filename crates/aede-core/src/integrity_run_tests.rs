use super::*;
use crate::model::AudioFile;
fn fixture() -> (std::path::PathBuf, Catalog) {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "aede-integrity-{}-{}-{}",
        std::process::id(),
        clock::now_nanoseconds(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir_all(root.join("music")).unwrap();
    std::fs::create_dir(root.join("data")).unwrap();
    let files = ["one.flac", "two.mp3"]
        .into_iter()
        .enumerate()
        .map(|(id, name)| {
            let path = root.join("music").join(name);
            std::fs::write(&path, name.as_bytes()).unwrap();
            AudioFile {
                id: id as u32,
                path: path.to_string_lossy().into_owned(),
                ..Default::default()
            }
        })
        .collect();
    let catalog = Catalog {
        files,
        roots: vec![root.join("music").to_string_lossy().into_owned()],
        ..Default::default()
    };
    (root, catalog)
}
#[test]
fn new_references_are_candidates_and_changed_missing_sources_never_replace_them() {
    let (root, catalog) = fixture();
    let data = root.join("data");
    let first = check(
        &catalog,
        &data,
        Mode::Missing,
        false,
        &|| false,
        &mut |_, _| {},
    )
    .unwrap();
    assert_eq!(first.counts.get("reference"), Some(&2));
    let before = integrity_store::load(&data).unwrap().unwrap();
    assert_eq!(
        before.files[&catalog.files[0].path].last.bytes,
        Some(b"one.flac".len() as u64)
    );
    let original = before.files[&catalog.files[0].path].reference.clone();
    std::fs::write(&catalog.files[0].path, b"changed bytes").unwrap();
    std::fs::remove_file(&catalog.files[1].path).unwrap();
    let next = check(&catalog, &data, Mode::All, false, &|| false, &mut |_, _| {}).unwrap();
    assert_eq!(next.counts.get("changed"), Some(&1));
    assert_eq!(next.counts.get("missing"), Some(&1));
    let after = integrity_store::load(&data).unwrap().unwrap();
    assert_eq!(after.files[&catalog.files[0].path].reference, original);
    assert_eq!(
        after.files[&catalog.files[0].path].last.bytes,
        Some(b"changed bytes".len() as u64)
    );
    assert_eq!(after.files[&catalog.files[1].path].last.bytes, None);
    let third = check(&catalog, &data, Mode::All, false, &|| false, &mut |_, _| {}).unwrap();
    assert_eq!(third.counts.get("changed"), Some(&1));
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn cancellation_checkpoints_completed_files_and_resume_rechecks_edits() {
    let (root, catalog) = fixture();
    let data = root.join("data");
    let stop = std::cell::Cell::new(false);
    let run = check(
        &catalog,
        &data,
        Mode::All,
        false,
        &|| stop.get(),
        &mut |done, _| {
            if done == 1 {
                stop.set(true);
            }
        },
    )
    .unwrap();
    assert_eq!(run.done, 1);
    assert!(run.cancelled);
    let before = integrity_store::load(&data).unwrap().unwrap();
    assert_eq!(before.files.len(), 1);
    let (path, state) = before.files.iter().next().unwrap();
    let reference = state.reference.clone();
    std::fs::write(path, b"edited during pause").unwrap();
    let resumed = check(
        &catalog,
        &data,
        Mode::Resume,
        false,
        &|| false,
        &mut |_, _| {},
    )
    .unwrap();
    assert_eq!(resumed.id, run.id);
    assert_eq!(resumed.done, 2);
    assert!(!resumed.cancelled);
    let after = integrity_store::load(&data).unwrap().unwrap();
    assert_eq!(after.files[path].reference, reference);
    assert_eq!(after.files[path].last.status, "changed");
    assert_eq!(after.runs.len(), 1);
    assert!(
        check(
            &catalog,
            &data,
            Mode::Resume,
            false,
            &|| false,
            &mut |_, _| {}
        )
        .is_err()
    );
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn an_unmounted_root_is_unavailable_not_a_set_of_deleted_files() {
    let (root, catalog) = fixture();
    let data = root.join("data");
    check(&catalog, &data, Mode::All, false, &|| false, &mut |_, _| {}).unwrap();
    std::fs::rename(root.join("music"), root.join("unmounted")).unwrap();
    let run = check(&catalog, &data, Mode::All, false, &|| false, &mut |_, _| {}).unwrap();
    assert_eq!(run.counts.get("unavailable"), Some(&2));
    assert!(!run.counts.contains_key("missing"));
    assert!(
        integrity_store::load(&data)
            .unwrap()
            .unwrap()
            .files
            .values()
            .all(|f| f.reference.is_some())
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[test]
fn integrity_checkpoints_round_trip_paths_with_literal_whitespace() {
    let (root, mut catalog) = fixture();
    let data = root.join("data");
    let path = root.join("music/one\twith\nwhitespace.flac");
    std::fs::rename(&catalog.files[0].path, &path).unwrap();
    let spelling = path.to_str().unwrap();
    catalog.files[0].path = spelling.into();

    let run = check(&catalog, &data, Mode::All, false, &|| false, &mut |_, _| {}).unwrap();
    assert_eq!(run.counts.get("reference"), Some(&2));
    let mut held = integrity_store::load(&data).unwrap().unwrap();
    let state = held.files[spelling].clone();
    assert_eq!(state.last.status, "reference");
    let album_key = format!("release:example:{spelling}");
    let track_key = format!("track:{spelling}");
    let reference = state.reference.clone().unwrap();
    held.rip_references.insert(
        album_key.clone(),
        BTreeMap::from([(track_key.clone(), reference.clone())]),
    );
    integrity_store::save(&held, &data).unwrap();
    let reopened = integrity_store::load(&data).unwrap().unwrap();
    assert_eq!(reopened.rip_references[&album_key][&track_key], reference);
    held.files.insert("bad\0path".into(), state);
    assert!(held.validate().is_err());
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[test]
fn resuming_rechecks_exclusions_before_reusing_an_unchanged_observation() {
    let (root, mut catalog) = fixture();
    let data = root.join("data");
    let excluded = root.join("music/excluded");
    let unrelated = root.join("unused");
    std::fs::create_dir(&unrelated).unwrap();
    std::os::unix::fs::symlink(&unrelated, &excluded).unwrap();
    catalog.excluded.push(excluded.to_str().unwrap().into());

    let stop = std::cell::Cell::new(false);
    let first = check(
        &catalog,
        &data,
        Mode::All,
        false,
        &|| stop.get(),
        &mut |done, _| stop.set(done == 1),
    )
    .unwrap();
    assert!(first.cancelled);
    let before = integrity_store::load(&data).unwrap().unwrap();
    let path = &catalog.files[0].path;
    let state = &before.files[path];
    let stamp = integrity_sources::stamp(Path::new(path)).unwrap();
    assert_eq!(state.last.stamp.as_deref(), Some(stamp.as_str()));

    std::fs::remove_file(&excluded).unwrap();
    std::os::unix::fs::symlink(path, &excluded).unwrap();
    assert_eq!(integrity_sources::stamp(Path::new(path)).unwrap(), stamp);

    let resumed = check(
        &catalog,
        &data,
        Mode::Resume,
        false,
        &|| false,
        &mut |_, _| {},
    )
    .unwrap();
    assert_eq!(resumed.id, first.id);
    assert_eq!(resumed.counts.get("unreadable"), Some(&1));
    let after = integrity_store::load(&data).unwrap().unwrap();
    assert_eq!(after.files[path].reference, state.reference);
    assert_eq!(after.files[path].reference_at, state.reference_at);
    assert_eq!(after.files[path].last.status, "unreadable");
    assert!(after.files[path].last.digest.is_none());
    std::fs::remove_dir_all(root).unwrap();
}
#[cfg(unix)]
#[test]
fn restored_or_symlinked_paths_cannot_authorize_reads_outside_watched_roots() {
    let (root, mut catalog) = fixture();
    let data = root.join("data");
    let outside = root.join("private.txt");
    std::fs::write(&outside, b"private content").unwrap();
    let linked = root.join("music/link.flac");
    std::os::unix::fs::symlink(&outside, &linked).unwrap();
    catalog.files.push(AudioFile {
        id: 2,
        path: linked.to_string_lossy().into_owned(),
        ..Default::default()
    });
    check(&catalog, &data, Mode::All, false, &|| false, &mut |_, _| {}).unwrap();
    let store = integrity_store::load(&data).unwrap().unwrap();
    assert!(store.files[linked.to_str().unwrap()].reference.is_none());
    assert!(store.files[linked.to_str().unwrap()].last.digest.is_none());
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn exact_audio_duplicates_keep_container_changes_distinct_from_sample_changes() {
    let (root, mut catalog) = fixture();
    let mut wav = b"RIFF".to_vec();
    wav.extend(44u32.to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(2u16.to_le_bytes());
    wav.extend(44100u32.to_le_bytes());
    wav.extend(176400u32.to_le_bytes());
    wav.extend(4u16.to_le_bytes());
    wav.extend(16u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(8u32.to_le_bytes());
    for n in [1i16, -2, 32767, -32768] {
        wav.extend(n.to_le_bytes());
    }
    for (i, file) in catalog.files.iter_mut().enumerate() {
        file.path = root
            .join(format!("music/{i}.wav"))
            .to_string_lossy()
            .into_owned();
        if i == 1 {
            wav.extend(b"JUNK");
            wav.extend(4u32.to_le_bytes());
            wav.extend(b"meta");
            let size = (wav.len() - 8) as u32;
            wav[4..8].copy_from_slice(&size.to_le_bytes());
        }
        std::fs::write(&file.path, &wav).unwrap();
    }
    let data = root.join("data");
    check(&catalog, &data, Mode::All, true, &|| false, &mut |_, _| {}).unwrap();
    let store = integrity_store::load(&data).unwrap().unwrap();
    let selection = Selection::new(&catalog, &store).unwrap();
    use crate::integrity_duplicates::{Kind, groups};
    assert!(groups(&catalog, &store, &selection, Kind::File).is_empty());
    assert_eq!(groups(&catalog, &store, &selection, Kind::Pcm).len(), 1);
    wav[44] = 3;
    std::fs::write(&catalog.files[1].path, &wav).unwrap();
    check(&catalog, &data, Mode::All, true, &|| false, &mut |_, _| {}).unwrap();
    let store = integrity_store::load(&data).unwrap().unwrap();
    assert!(groups(&catalog, &store, &selection, Kind::Pcm).is_empty());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn resuming_reference_creation_rechecks_files_modified_after_the_checkpoint() {
    let (root, catalog) = fixture();
    let data = root.join("data");
    let stop = std::cell::Cell::new(false);
    let run = check(
        &catalog,
        &data,
        Mode::Missing,
        false,
        &|| stop.get(),
        &mut |done, _| {
            if done == 1 {
                stop.set(true)
            }
        },
    )
    .unwrap();
    let before = integrity_store::load(&data).unwrap().unwrap();
    let (path, state) = before.files.iter().next().unwrap();
    let reference = state.reference.clone();
    std::fs::write(path, b"modified while reference creation was paused").unwrap();
    let resumed = check(
        &catalog,
        &data,
        Mode::Resume,
        false,
        &|| false,
        &mut |_, _| {},
    )
    .unwrap();
    assert_eq!(resumed.id, run.id);
    assert_eq!(resumed.counts.get("changed"), Some(&1));
    let after = integrity_store::load(&data).unwrap().unwrap();
    assert_eq!(after.files[path].reference, reference);
    assert_eq!(after.files[path].last.status, "changed");
    std::fs::remove_dir_all(root).unwrap();
}
