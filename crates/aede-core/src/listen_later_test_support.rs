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
