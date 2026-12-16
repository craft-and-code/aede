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
    ] {
        assert!(!is_booklet(name));
    }
}

#[test]
fn only_adjacent_named_pdfs_are_exposed_and_original_bytes_remain_unchanged() {
    let fixture = Fixture::new();
    let path = fixture.0.join("Digital Booklet.PDF");
    let bytes = b"%PDF-1.7\nexample\n%%EOF";
    fs::write(&path, bytes).unwrap();
    fs::write(fixture.0.join("cover.pdf"), bytes).unwrap();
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
