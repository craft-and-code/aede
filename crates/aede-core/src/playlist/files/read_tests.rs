use super::*;
use crate::playlist::files::test_support::Fixture;

#[test]
fn playlists_from_the_shared_cli_renderer_are_read_as_both_supported_dialects() {
    use crate::playlist::{Style, try_render};
    let fixture = Fixture::new();
    let catalog = crate::model::build(
        vec![crate::model::ScannedFile {
            path: fixture.0.join("01.flac").to_str().unwrap().into(),
            size: 1,
            mtime: 0,
            tags: crate::tags::RawTags::default(),
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }],
        vec![],
        0,
        &[],
    );
    for (name, style) in [
        ("extended.m3u", Style::Extended),
        ("simple.m3u", Style::Simple),
    ] {
        let content = try_render(&catalog, &[0, 0], Some(&fixture.0), style).unwrap();
        let path = fixture.0.join(name);
        fs::write(&path, &content).unwrap();
        let document = read(&fixture.roots(), &[], &metadata(&path).unwrap().id).unwrap();
        assert_eq!(document.content, content);
        assert_eq!(document.track_count, 2);
        assert_eq!(document.content.matches("01.flac").count(), 2);
    }
}

#[test]
fn simple_and_extended_text_preserve_bom_crlf_duplicates_and_foreign_entries_without_following_them()
 {
    let fixture = Fixture::new();
    for (filename, content, count) in [
        ("simple.m3u", "01.flac\n./#second.flac\n", 2),
        (
            "extended.m3u8",
            "\u{feff}#EXTM3U\r\n#EXTINF:1,First\r\n01.flac\r\n01.flac\r\n../absent.flac\r\nhttps://invalid.example/radio\r\n",
            4,
        ),
    ] {
        let path = fixture.0.join(filename);
        fs::write(&path, content).unwrap();
        let file = metadata(&path).unwrap();
        let answer = read(&fixture.roots(), &[], &file.id).unwrap();
        assert_eq!(answer.content, content);
        assert_eq!(answer.track_count, count);
        assert_eq!(fs::read(path).unwrap(), content.as_bytes());
    }
}

#[test]
fn initial_whitespace_before_a_hash_is_part_of_an_entry_not_a_comment() {
    let fixture = Fixture::new();
    let path = fixture.0.join("whitespace.m3u8");
    let content = "\u{feff}#EXTM3U\r\n \r\n #track.flac\r\n\u{3000}#other.flac\r\n #track.flac\r\n";
    fs::write(&path, content).unwrap();
    let document = read(&fixture.roots(), &[], &metadata(&path).unwrap().id).unwrap();
    assert_eq!(document.content, content);
    assert_eq!(document.track_count, 3);
}

#[test]
fn bare_carriage_returns_are_not_counted_as_playable_entry_text() {
    let fixture = Fixture::new();
    let path = fixture.0.join("carriage-return.m3u");
    for content in ["01.flac\r02.flac\n", "01.flac\r"] {
        fs::write(&path, content).unwrap();
        let file = metadata(&path).unwrap();
        assert!(matches!(
            read(&fixture.roots(), &[], &file.id),
            Err(Error::InvalidText)
        ));
        assert_eq!(fs::read_to_string(&path).unwrap(), content);
    }

    let content = "01.flac\r\n02.flac\n03.flac";
    fs::write(&path, content).unwrap();
    let file = metadata(&path).unwrap();
    let document = read(&fixture.roots(), &[], &file.id).unwrap();
    assert_eq!(document.content, content);
    assert_eq!(document.track_count, 3);
}

#[test]
fn invalid_oversized_and_excessive_entry_files_are_listed_but_detail_is_refused() {
    let fixture = Fixture::new();
    for (name, content, reason) in [
        ("utf8.m3u", vec![0xff], Error::InvalidText),
        ("binary.m3u", b"01.flac\0\n".to_vec(), Error::InvalidText),
        (
            "many.m3u",
            b"01.flac\n".repeat(MAX_TRACKS + 1),
            Error::TooLarge,
        ),
    ] {
        let path = fixture.0.join(name);
        fs::write(&path, &content).unwrap();
        assert!(
            matches!(read(&fixture.roots(), &[], &metadata(&path).unwrap().id), Err(error) if error == reason)
        );
        assert_eq!(fs::read(path).unwrap(), content);
    }
    let oversized = fixture.0.join("large.m3u");
    fs::File::create(&oversized)
        .unwrap()
        .set_len(MAX_BYTES + 1)
        .unwrap();
    assert_eq!(discover(&fixture.roots(), &[]).unwrap().files.len(), 4);
    assert!(matches!(
        read(&fixture.roots(), &[], &metadata(&oversized).unwrap().id),
        Err(Error::TooLarge)
    ));
}

#[test]
fn replacement_between_inspection_and_open_is_refused_without_reading_the_replacement() {
    let fixture = Fixture::new();
    let path = fixture.0.join("changed.m3u");
    fs::write(&path, b"original.flac\n").unwrap();
    let file = metadata(&path).unwrap();
    let answer = read_file(file, |path| {
        fs::rename(path, path.with_extension("held")).unwrap();
        fs::write(path, b"replacement.flac\n").unwrap();
        fs::File::open(path)
    });
    assert!(matches!(answer, Err(Error::Changed)));
    assert_eq!(fs::read(&path).unwrap(), b"replacement.flac\n");
    assert_eq!(
        fs::read(path.with_extension("held")).unwrap(),
        b"original.flac\n"
    );
}

#[test]
#[cfg(unix)]
fn in_place_playlist_edits_with_a_restored_mtime_are_refused() {
    let fixture = Fixture::new();
    let path = fixture.0.join("changed-in-place.m3u");
    let original = "first.flac\n";
    let replacement = "other.flac\n";
    assert_eq!(original.len(), replacement.len());
    fs::write(&path, original).unwrap();
    let before = fs::metadata(&path).unwrap();
    let time = fs::FileTimes::new().set_modified(before.modified().unwrap());
    let result = read_file(metadata(&path).unwrap(), |path| {
        for _ in 0..=100 {
            fs::write(path, replacement)?;
            fs::OpenOptions::new()
                .write(true)
                .open(path)?
                .set_times(time)?;
            if !crate::scan::same_file_snapshot(&before, &fs::metadata(path)?) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let opened = fs::File::open(path)?;
        let changed = opened.metadata()?;
        assert_eq!(before.modified()?, changed.modified()?);
        assert!(!crate::scan::same_file_snapshot(&before, &changed));
        Ok(opened)
    });
    assert!(matches!(result, Err(Error::Changed)));
    assert_eq!(fs::read_to_string(path).unwrap(), replacement);
}

#[test]
fn a_playlist_that_grew_after_budget_admission_requires_a_fresh_read() {
    let fixture = Fixture::new();
    let path = fixture.0.join("longer.m3u");
    fs::write(&path, "01.flac\n").unwrap();
    let before = safe_path(&path).unwrap();
    let file = metadata(&path).unwrap();

    let updated = "01.flac\n02.flac\n";
    fs::write(&path, updated).unwrap();
    assert!(matches!(
        read_inspected_file(file.clone(), &before, |path| fs::File::open(path)),
        Err(Error::Changed)
    ));
    let admitted = read_file(file, |path| fs::File::open(path)).unwrap();
    assert_eq!(admitted.content, updated);
    assert_eq!(admitted.track_count, 2);
}

#[test]
fn a_short_read_does_not_publish_a_valid_utf8_excerpt_as_the_whole_playlist() {
    use std::io::{Seek, SeekFrom};

    let fixture = Fixture::new();
    let path = fixture.0.join("partial.m3u");
    let first = "01.flac\n";
    let content = format!("{first}02.flac\n");
    fs::write(&path, &content).unwrap();
    let file = metadata(&path).unwrap();
    let result = read_file(file, |path| {
        let mut handle = fs::File::open(path)?;
        handle.seek(SeekFrom::Start(first.len() as u64))?;
        Ok(handle)
    });
    assert!(matches!(result, Err(Error::Changed)));
    let document = read(&fixture.roots(), &[], &metadata(&path).unwrap().id).unwrap();
    assert_eq!(document.content, content);
    assert_eq!(document.track_count, 2);
}

#[cfg(unix)]
#[test]
fn a_root_alias_changed_during_read_cannot_publish_content_from_the_previous_root() {
    use std::os::unix::fs::symlink;
    let fixture = Fixture::new();
    let other = Fixture::new();
    let alias = other.0.join("root");
    symlink(&fixture.0, &alias).unwrap();
    let path = fixture.0.join("selection.m3u");
    fs::write(&path, b"01.flac\n").unwrap();
    let roots = vec![alias.to_str().unwrap().into()];
    let answer = read_with_open(&roots, &[], &metadata(&path).unwrap().id, |path| {
        fs::remove_file(&alias).unwrap();
        symlink(&other.0, &alias).unwrap();
        fs::File::open(path)
    });
    assert!(matches!(answer, Err(Error::Changed)));
    assert_eq!(fs::read(path).unwrap(), b"01.flac\n");
}

#[test]
fn batch_read_preserves_order_and_text_and_keeps_individual_failures_separate() {
    let fixture = Fixture::new();
    let good = fixture.0.join("good.m3u");
    let bad = fixture.0.join("bad.m3u");
    let excluded = fixture.0.join("private");
    fs::create_dir(&excluded).unwrap();
    let hidden = excluded.join("hidden.m3u");
    let text = "\u{feff}#EXTM3U\r\nhttps://example.invalid/not-fetched\r\n";
    fs::write(&good, text).unwrap();
    fs::write(&bad, [0xff]).unwrap();
    fs::write(&hidden, text).unwrap();
    let ids = [&good, &bad, &hidden].map(|path| metadata(path).unwrap().id);
    let result = read_batch(&fixture.roots(), &[excluded.to_str().unwrap().into()], &ids).unwrap();
    assert_eq!(result.len(), 3);
    assert_eq!(result[0].as_ref().unwrap().content, text);
    assert!(matches!(result[1], Err(Error::InvalidText)));
    assert!(matches!(result[2], Err(Error::NotFound)));
    assert!(matches!(
        read_batch(&fixture.roots(), &[], &vec![ids[0].clone(); 51]),
        Err(Error::TooLarge)
    ));
    assert_eq!(fs::read(good).unwrap(), text.as_bytes());
}

#[test]
fn invalid_content_still_consumes_the_aggregate_batch_budget() {
    let fixture = Fixture::new();
    let paths = ["one.m3u", "two.m3u", "three.m3u"].map(|name| fixture.0.join(name));
    for path in &paths[..2] {
        fs::File::create(path).unwrap().set_len(MAX_BYTES).unwrap();
    }
    fs::write(&paths[2], b"x").unwrap();
    let ids = paths.map(|path| metadata(&path).unwrap().id);
    assert!(matches!(
        read_batch(&fixture.roots(), &[], &ids),
        Err(Error::TooLarge)
    ));
}

#[test]
fn an_oversized_playlist_keeps_its_error_without_spending_other_files_read_budget() {
    let fixture = Fixture::new();
    let oversized = fixture.0.join("oversized.m3u");
    std::fs::File::create(&oversized)
        .unwrap()
        .set_len(MAX_BATCH_BYTES + 1)
        .unwrap();
    let neighbor = fixture.0.join("valid.m3u");
    fs::write(&neighbor, "one.flac\n").unwrap();
    let ids = [oversized, neighbor].map(|path| metadata(&path).unwrap().id);
    let rows = read_batch(&fixture.roots(), &[], &ids).unwrap();
    assert_eq!(rows.len(), 2);
    assert!(matches!(rows[0], Err(Error::TooLarge)));
    assert_eq!(rows[1].as_ref().unwrap().content, "one.flac\n");
}

#[test]
fn inventory_content_projection_does_not_rediscover_later_files_or_accept_new_scope() {
    let fixture = Fixture::new();
    let roots = fixture.roots();
    let first = fixture.0.join("first.m3u");
    let later = fixture.0.join("later.m3u");
    fs::write(&first, "one.flac\n").unwrap();
    let inventory = discover(&roots, &[]).unwrap();
    fs::write(&later, "two.flac\n").unwrap();
    let ids = [first, later].map(|path| metadata(&path).unwrap().id);
    let window = inventory.read_page(&roots, &[], &ids).unwrap();
    assert_eq!(window[0].as_ref().unwrap().content, "one.flac\n");
    assert!(matches!(window[1], Err(Error::NotFound)));
    assert!(matches!(
        inventory.read_page(&[], &[], &ids),
        Err(Error::Changed)
    ));
    assert!(matches!(
        inventory.read_page(&[], &roots, &ids),
        Err(Error::Changed)
    ));
}
