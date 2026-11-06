use super::*;
use crate::{
    model,
    user::{EntityRef, UserData},
};
#[test]
fn literal_search_reuses_graph_fields_aliases_and_exact_owner_annotations() {
    let mut catalog = model::build(
        vec![
            model::tests::track(
                "/music/ensemble/first/one.flac",
                &[
                    ("title", "First light"),
                    ("artist", "The ensemble"),
                    ("albumartist", "The ensemble"),
                    ("album", "Horizons"),
                    ("genre", "Chamber jazz"),
                    ("label", "Example records"),
                ],
                42000,
            ),
            model::tests::track(
                "/music/ensemble/second/two.flac",
                &[
                    ("title", "Second light"),
                    ("artist", "The ensemble"),
                    ("albumartist", "The ensemble"),
                    ("album", "Dawn"),
                ],
                43000,
            ),
        ],
        vec!["/music".into()],
        0,
        &[],
    );
    catalog.artists[0].aliases.push("An alternate name".into());
    let mut data = UserData::default();
    let track = EntityRef::of(&catalog, EntityKind::Track, 0).unwrap();
    data.entry("first", &track, 1)
        .tags
        .insert("private label".into());
    data.save_collection("first", "Private needle", "title:first", 1)
        .unwrap();
    let first = Context::new(&catalog, &data, "first");
    let second = Context::new(&catalog, &data, "second");
    assert_eq!(catalogue(&first, "Chamber jazz").tracks, vec![0]);
    assert_eq!(catalogue(&first, "Example records").albums.len(), 1);
    assert_eq!(catalogue(&first, "alternate name").artists, vec![0]);
    assert_eq!(catalogue(&first, "private label").tracks, vec![0]);
    assert!(catalogue(&second, "private label").tracks.is_empty());
    assert_eq!(catalogue(&first, "needle").collections.len(), 1);
    assert!(catalogue(&second, "needle").collections.is_empty());
    assert!(catalogue(&first, "artist:ensemble").tracks.is_empty());
    assert!(catalogue(&first, "   ").tracks.is_empty());
}

#[test]
fn collection_scopes_expand_complete_albums_without_repeating_tracks() {
    let catalog = model::build(
        [
            ("01", "Signal", "Night"),
            ("02", "Interlude", "Night"),
            ("03", "Morning", "Dawn"),
        ]
        .into_iter()
        .map(|(number, title, album)| {
            model::tests::track(
                &format!("/music/signal/{album}/{number}.flac"),
                &[
                    ("title", title),
                    ("album", album),
                    ("artist", "Signal Ensemble"),
                    ("albumartist", "Signal Ensemble"),
                ],
                42_000,
            )
        })
        .collect(),
        vec!["/music".into()],
        0,
        &[],
    );
    let data = UserData::default();
    let context = Context::new(&catalog, &data, "listener");
    let titles = |value, scope| {
        let rule = collection_expression(value, scope).unwrap();
        let expression = query::parse(&rule).unwrap();
        query::run(&expression, &context)
            .into_iter()
            .map(|id| catalog.track(id).unwrap().title.as_str())
            .collect::<BTreeSet<_>>()
    };
    assert_eq!(
        titles("Interlude", CollectionScope::Tracks),
        BTreeSet::from(["Interlude"])
    );
    assert_eq!(
        titles("Interlude", CollectionScope::Albums),
        BTreeSet::from(["Interlude", "Signal"])
    );
    assert!(titles("Interlude", CollectionScope::Artists).is_empty());
    assert_eq!(titles("Signal Ensemble", CollectionScope::Artists).len(), 3);
    assert_eq!(titles("Signal", CollectionScope::All).len(), 3);
}
