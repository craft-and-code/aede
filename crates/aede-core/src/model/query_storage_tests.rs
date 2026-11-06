#[test]
fn edition_bytes_deduplicate_images_and_keep_disc_missing_and_overflow_distinct() {
    let mut catalog = crate::model::build(
        vec![
            crate::model::tests::track(
                "/music/album/one.flac",
                &[
                    ("album", "Horizons"),
                    ("artist", "Ensemble"),
                    ("discnumber", "1"),
                ],
                1000,
            ),
            crate::model::tests::track(
                "/music/album/two.flac",
                &[
                    ("album", "Horizons"),
                    ("artist", "Ensemble"),
                    ("discnumber", "2"),
                ],
                2000,
            ),
        ],
        vec!["/music".into()],
        0,
        &[],
    );
    let release = catalog.tracks[0].release_id.unwrap();
    catalog.files[0].size = 1000;
    catalog.files[1].size = 2000;
    assert_eq!(catalog.release_source_bytes(release, None), Some(3000));
    assert_eq!(
        catalog.release_source_bytes(release, Some(Some(1))),
        Some(1000)
    );
    assert_eq!(
        catalog.release_source_bytes(release, Some(Some(2))),
        Some(2000)
    );
    catalog.tracks[1].file_id = catalog.tracks[0].file_id;
    assert_eq!(catalog.release_source_bytes(release, None), Some(1000));
    catalog.tracks[1].file_id = 1;
    catalog.files[1].size = u64::MAX;
    assert_eq!(catalog.release_source_bytes(release, None), None);
    catalog.tracks[1].file_id = 999;
    assert_eq!(catalog.release_source_bytes(release, None), None);
    assert_eq!(catalog.release_source_bytes(999, None), None);
}
