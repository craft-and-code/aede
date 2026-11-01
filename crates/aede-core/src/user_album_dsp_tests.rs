use super::*;
#[test]
fn release_corrections_survive_storage_are_private_and_clear_without_losing_notes() {
    let catalog = super::super::test_support::library(&["/m/01.flac", "/m/02.flac"]);
    let album = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
    let mut source = aede_audio::playback::PlaybackProfile::neutral();
    source.preamp = -3.;
    let profile = Arc::new(AlbumProfile::from_profile(&source).unwrap());
    let mut data = UserData::default();
    data.entry("alice", &album, 1).album_dsp = Some(profile.clone());
    assert!(!data.annotations[0].is_empty());
    let loaded = super::super::from_json(&super::super::to_json(&data)).unwrap();
    assert_eq!(
        AlbumDspBindings::new(&loaded, "alice")
            .track_sources(&catalog)
            .len(),
        2
    );
    assert!(
        AlbumDspBindings::new(&loaded, "bob")
            .track_sources(&catalog)
            .is_empty()
    );
    let snapshot = AlbumDspBindings::new(&loaded, "alice");
    let entry = data.entry("alice", &album, 2);
    entry.note = Some("Keep".into());
    entry.album_dsp = None;
    assert!(!entry.is_empty());
    assert_eq!(snapshot.for_album(Some(&album)), Some(profile));
    assert!(
        AlbumDspBindings::new(&data, "alice")
            .for_album(Some(&album))
            .is_none()
    );
}
