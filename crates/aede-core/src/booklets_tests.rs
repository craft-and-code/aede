use super::test_support::Fixture;
use super::*;
#[test]
fn booklet_names_are_case_insensitive_and_do_not_include_other_documents() {
    for name in [
        "Digital Booklet.pdf",
        "Artist - DIGITAL BOOKLET.PDF",
        "Digital_Booklet - English.pdf",
    ] {
        assert!(is_booklet(name));
    }
    for name in [
        "cover.pdf",
        "Digital Booklet.pdf.exe",
        "Digital Booklet.jpg",
        "booklet.pdf",
        ".Digital Booklet.pdf",
        "._Digital Booklet.pdf",
    ] {
        assert!(!is_booklet(name));
    }
}

#[test]
fn adjacent_video_admission_checks_the_container_before_any_range_can_be_read() {
    use crate::model::{Catalog, Release};
    let fixture = Fixture::new();
    let roots = fixture.roots();
    let catalog = Catalog {
        roots: roots.clone(),
        ..Default::default()
    };
    let release = Release {
        folder: roots[0].clone(),
        ..Default::default()
    };
    let source = AlbumSource::new(&catalog, &release).unwrap();
    fs::write(fixture.0.join("uncatalogued.webm"), b"Not a video").unwrap();
    let bytes = b"\x1a\x45\xdf\xa3fixture video";
    fs::write(fixture.0.join("recorded.webm"), bytes).unwrap();

    let invalid = discover_named(
        &fixture.0,
        &roots,
        &[],
        |name| name == "uncatalogued.webm",
        |_| true,
    )
    .unwrap()
    .remove(0);
    assert!(matches!(
        source.open_video(&invalid.id),
        Err(Error::Unavailable)
    ));
    let listed = source.videos().unwrap();
    assert_eq!(listed.len(), 1);
    let mut admitted = source.open_video(&listed[0].id).unwrap();
    assert_eq!(admitted.mime(), "video/webm");
    assert_eq!(admitted.read(4, 7).unwrap(), &bytes[4..11]);
    assert_eq!(admitted.read(0, 4).unwrap(), &bytes[..4]);
}

#[test]
fn only_adjacent_named_pdfs_are_exposed_and_original_bytes_remain_unchanged() {
    let fixture = Fixture::new();
    let path = fixture.0.join("Digital Booklet.PDF");
    let bytes = b"%PDF-1.7\nexample\n%%EOF";
    fs::write(&path, bytes).unwrap();
    fs::write(fixture.0.join("cover.pdf"), bytes).unwrap();
    fs::write(
        fixture.0.join("._Digital Booklet.PDF"),
        b"filesystem companion",
    )
    .unwrap();
    fs::create_dir(fixture.0.join("extra")).unwrap();
    fs::write(fixture.0.join("extra/Digital Booklet.pdf"), bytes).unwrap();
    let found = discover(&fixture.0, &fixture.roots(), &[]).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].name, "Digital Booklet.PDF");
    assert_eq!(
        read(&fixture.0, &fixture.roots(), &[], &found[0].id).unwrap(),
        bytes
    );
    assert_eq!(fs::read(path).unwrap(), bytes);
    assert!(read(&fixture.0, &fixture.roots(), &[], "../private.pdf").is_err());
    assert!(discover(&fixture.0, &[], &[]).is_err());
    assert!(discover(&fixture.0, &fixture.roots(), &fixture.roots()).is_err());
}

#[test]
fn a_booklet_that_disappears_during_discovery_does_not_hide_its_neighbours() {
    let fixture = Fixture::new();
    let removed = "Digital Booklet - moved.pdf";
    let existing = "Digital Booklet.pdf";
    for name in [removed, existing] {
        fs::write(fixture.0.join(name), b"%PDF-1.7\nfixture").unwrap();
    }
    let found = discover_named(
        &fixture.0,
        &fixture.roots(),
        &[],
        |name| {
            if name == removed {
                fs::remove_file(fixture.0.join(name)).unwrap();
            }
            is_booklet(name)
        },
        |_| true,
    )
    .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].name, existing);
}

#[test]
fn known_album_documents_stay_readable_after_their_listings_reach_capacity() {
    use crate::model::{Catalog, Release};

    let fixture = Fixture::new();
    let roots = fixture.roots();
    let source = AlbumSource::new(
        &Catalog {
            roots: roots.clone(),
            ..Default::default()
        },
        &Release {
            folder: roots[0].clone(),
            ..Default::default()
        },
    )
    .unwrap();
    let pdf = b"%PDF-1.7\nselected booklet";
    let video = b"\x1a\x45\xdf\xa3selected video";
    fs::write(fixture.0.join("Digital Booklet.pdf"), pdf).unwrap();
    let video_path = fixture.0.join("Selected.webm");
    fs::write(&video_path, video).unwrap();
    let pdf_id = source.discover().unwrap().remove(0).id;
    let video_row = source.videos().unwrap().remove(0);
    for index in 0..32 {
        fs::write(fixture.0.join(format!("Digital Booklet {index}.pdf")), pdf).unwrap();
        fs::write(fixture.0.join(format!("Extra {index}.webm")), video).unwrap();
    }
    assert!(matches!(source.discover(), Err(Error::TooLarge)));
    assert!(matches!(source.videos(), Err(Error::TooLarge)));
    assert_eq!(source.read(&pdf_id).unwrap(), pdf);
    assert_eq!(read(&fixture.0, &roots, &[], &pdf_id).unwrap(), pdf);
    assert_eq!(
        source
            .open_video(&video_row.id)
            .unwrap()
            .read(4, 8)
            .unwrap(),
        &video[4..12]
    );
    let (path, selected) = source
        .video_by_selection_key(&video_row.selection_key)
        .unwrap();
    assert_eq!(path, video_path.canonicalize().unwrap());
    assert_eq!(selected.id, video_row.id);
}

#[cfg(unix)]
#[test]
fn booklet_listing_and_read_accept_a_precise_pre_epoch_file_date() {
    use std::time::Duration;

    let fixture = Fixture::new();
    let path = fixture.0.join("Digital Booklet - archive.pdf");
    let bytes = b"%PDF-1.7\narchived booklet";
    fs::write(&path, bytes).unwrap();
    fs::write(
        fixture.0.join("Digital Booklet.pdf"),
        b"%PDF-1.7\ncurrent booklet",
    )
    .unwrap();
    let file = fs::File::options().write(true).open(&path).unwrap();
    let set_time = |modified| {
        file.set_times(fs::FileTimes::new().set_modified(modified))
            .unwrap();
        assert_eq!(file.metadata().unwrap().modified().unwrap(), modified);
    };
    set_time(UNIX_EPOCH - Duration::from_secs(2));

    let mut found = discover(&fixture.0, &fixture.roots(), &[]).unwrap();
    assert_eq!(found.len(), 2);
    let archived = found.remove(0);
    assert_eq!(archived.name, "Digital Booklet - archive.pdf");
    assert_eq!(
        read(&fixture.0, &fixture.roots(), &[], &archived.id).unwrap(),
        bytes
    );

    set_time(UNIX_EPOCH + Duration::from_secs(2));
    assert_eq!(
        read(&fixture.0, &fixture.roots(), &[], &archived.id),
        Err(Error::Changed)
    );
    assert_eq!(
        discover(&fixture.0, &fixture.roots(), &[]).unwrap().len(),
        2
    );
}

#[cfg(unix)]
#[test]
fn in_place_booklet_and_video_edits_invalidate_old_ids_even_with_matching_mtime() {
    use crate::model::{Catalog, Release};
    use std::os::unix::fs::MetadataExt;
    use std::time::{Duration, Instant};

    let fixture = Fixture::new();
    let roots = fixture.roots();
    let album = AlbumSource::new(
        &Catalog {
            roots: roots.clone(),
            ..Default::default()
        },
        &Release {
            folder: roots[0].clone(),
            ..Default::default()
        },
    )
    .unwrap();
    let booklet = fixture.0.join("Digital Booklet.pdf");
    let video = fixture.0.join("Video.webm");
    fs::write(&booklet, b"%PDF-1.7\nold booklet").unwrap();
    fs::write(&video, b"\x1a\x45\xdf\xa3old video").unwrap();
    let old_booklet = album.discover().unwrap().remove(0);
    let old_video = album.videos().unwrap().remove(0);
    let mut opened_video = album.open_video(&old_video.id).unwrap();

    let rewrite = |path: &Path, replacement: &[u8]| {
        let before = fs::metadata(path).unwrap();
        let modified = before.modified().unwrap();
        fs::write(path, replacement).unwrap();
        let file = fs::File::options().write(true).open(path).unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            file.set_times(fs::FileTimes::new().set_modified(modified))
                .unwrap();
            let after = file.metadata().unwrap();
            assert_eq!(after.modified().unwrap(), modified);
            assert_eq!(after.len(), before.len());
            assert_eq!(after.ino(), before.ino());
            if (after.ctime(), after.ctime_nsec()) != (before.ctime(), before.ctime_nsec()) {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "file change time did not advance"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let new_booklet = b"%PDF-1.7\nnew booklet";
    let new_video = b"\x1a\x45\xdf\xa3new video";
    rewrite(&booklet, new_booklet);
    rewrite(&video, new_video);

    assert_eq!(album.read(&old_booklet.id), Err(Error::Changed));
    assert!(matches!(
        album.open_video(&old_video.id),
        Err(Error::Changed)
    ));
    assert_eq!(opened_video.read(4, 3), Err(Error::Changed));
    let current_booklet = album.discover().unwrap().remove(0);
    let current_video = album.videos().unwrap().remove(0);
    assert_eq!(album.read(&current_booklet.id).unwrap(), new_booklet);
    assert_eq!(current_video.selection_key, old_video.selection_key);
    assert_eq!(
        album
            .open_video(&current_video.id)
            .unwrap()
            .read(4, 3)
            .unwrap(),
        b"new"
    );
}

#[test]
fn changed_excessive_and_non_pdf_documents_are_refused() {
    let fixture = Fixture::new();
    let path = fixture.0.join("Digital Booklet.pdf");
    fs::write(&path, b"%PDF-1.7\nfirst").unwrap();
    let first = discover(&fixture.0, &fixture.roots(), &[])
        .unwrap()
        .remove(0);
    fs::write(&path, b"%PDF-1.7\nlonger replacement").unwrap();
    assert!(matches!(
        read(&fixture.0, &fixture.roots(), &[], &first.id),
        Err(Error::Changed)
    ));
    fs::write(&path, b"this is not a PDF").unwrap();
    let entry = discover(&fixture.0, &fixture.roots(), &[])
        .unwrap()
        .remove(0);
    assert_eq!(
        read(&fixture.0, &fixture.roots(), &[], &entry.id),
        Err(Error::InvalidPdf)
    );
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(MAX_BYTES + 1)
        .unwrap();
    let entry = discover(&fixture.0, &fixture.roots(), &[])
        .unwrap()
        .remove(0);
    assert_eq!(
        read(&fixture.0, &fixture.roots(), &[], &entry.id),
        Err(Error::TooLarge)
    );
}
#[cfg(unix)]
#[test]
fn symlinks_never_turn_other_files_into_album_booklets() {
    let fixture = Fixture::new();
    let other = Fixture::new();
    let path = other.0.join("private.pdf");
    fs::write(&path, b"%PDF-1.7").unwrap();
    std::os::unix::fs::symlink(path, fixture.0.join("Digital Booklet.pdf")).unwrap();
    assert!(
        discover(&fixture.0, &fixture.roots(), &[])
            .unwrap()
            .is_empty()
    );
}

#[cfg(unix)]
#[test]
fn booklet_file_exclusions_use_the_same_folder_identity_as_discovery() {
    let fixture = Fixture::new();
    let album = fixture.0.join("Album");
    fs::create_dir(&album).unwrap();
    let alias = fixture.0.join("Alias");
    std::os::unix::fs::symlink(&album, &alias).unwrap();
    let omitted = "Digital Booklet - draft.pdf";
    let retained = "Digital Booklet.pdf";
    for name in [omitted, retained] {
        fs::write(album.join(name), b"%PDF-1.7\nfixture").unwrap();
    }
    let roots = fixture.roots();
    let original = discover(&album, &roots, &[]).unwrap();
    let draft = original.iter().find(|row| row.name == omitted).unwrap();
    let exclusions = [alias.join(omitted).to_str().unwrap().to_owned()];
    for folder in [&album, &alias] {
        let rows = discover(folder, &roots, &exclusions).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, retained);
        assert_eq!(
            read(folder, &roots, &exclusions, &draft.id),
            Err(Error::Changed)
        );
        assert_eq!(
            read(folder, &roots, &exclusions, &rows[0].id).unwrap(),
            b"%PDF-1.7\nfixture"
        );
    }
}

#[test]
fn one_album_source_covers_disc_folders_deduplicates_and_retains_exclusions() {
    use crate::model::{AudioFile, Catalog, Release, Track};
    let fixture = Fixture::new();
    for folder in ["Disc 1", "Disc 2"] {
        fs::create_dir(fixture.0.join(folder)).unwrap();
        fs::write(
            fixture.0.join(folder).join("Digital Booklet.pdf"),
            b"%PDF-1.7\nfixture",
        )
        .unwrap();
    }
    let mut catalog = Catalog {
        roots: fixture.roots(),
        ..Default::default()
    };
    catalog.files = (0..2)
        .map(|id| AudioFile {
            id,
            path: fixture
                .0
                .join(format!("Disc {}/track.wav", id + 1))
                .to_str()
                .unwrap()
                .into(),
            ..Default::default()
        })
        .collect();
    catalog.tracks = (0..2)
        .map(|id| Track {
            id,
            file_id: id,
            release_id: Some(0),
            ..Default::default()
        })
        .collect();
    let release = Release {
        folder: fixture.0.join("Disc 1").to_str().unwrap().into(),
        track_ids: vec![0, 1],
        ..Default::default()
    };
    let source = AlbumSource::new(&catalog, &release).unwrap();
    let found = source.discover().unwrap();
    assert_eq!(found.len(), 2);
    assert_eq!(source.read(&found[0].id).unwrap(), b"%PDF-1.7\nfixture");
    catalog.excluded = vec![fixture.0.join("Disc 1").to_str().unwrap().into()];
    let restricted = AlbumSource::new(&catalog, &release).unwrap();
    assert_ne!(source, restricted);
    assert_eq!(restricted.discover().unwrap().len(), 1);
    catalog.excluded = fixture.roots();
    assert!(
        AlbumSource::new(&catalog, &release)
            .unwrap()
            .discover()
            .unwrap()
            .is_empty()
    );
}
