use crate::{
    model::{self, Catalog, EntityKind},
    user::EntityRef,
};
pub(super) fn library() -> (Catalog, EntityRef, EntityRef, EntityRef) {
    let files = ["/music/Album/01.flac", "/music/Album/02.flac"]
        .iter()
        .map(|path| {
            model::tests::track(path, &[("album", "Example"), ("artist", "Fictional")], 1000)
        })
        .collect();
    let catalog = model::build(files, vec!["/music".into()], 0, &[]);
    let first = EntityRef::of(&catalog, EntityKind::Track, catalog.tracks[0].id).unwrap();
    let second = EntityRef::of(&catalog, EntityKind::Track, catalog.tracks[1].id).unwrap();
    let album = EntityRef::of(&catalog, EntityKind::Release, catalog.releases[0].id).unwrap();
    (catalog, first, second, album)
}

pub(super) fn collection_library() -> Catalog {
    let files = [
        ("/music/Complete/01.flac", "Complete"),
        ("/music/Complete/02.flac", "Complete"),
        ("/music/Complete/03.flac", "Complete"),
        ("/music/Partial/01.flac", "Partial"),
        ("/music/Partial/02.flac", "Partial"),
        ("/music/Partial/03.flac", "Partial"),
    ]
    .into_iter()
    .map(|(path, album)| {
        model::tests::track(path, &[("album", album), ("artist", "Fictional")], 1000)
    })
    .collect();
    model::build(files, vec!["/music".into()], 0, &[])
}

pub(super) fn large_collection_album() -> Catalog {
    let files = (1..=300)
        .map(|index| {
            model::tests::track(
                &format!("/music/Box/{index:03}.flac"),
                &[("album", "Box"), ("artist", "Fictional")],
                1000,
            )
        })
        .collect();
    model::build(files, vec!["/music".into()], 0, &[])
}
