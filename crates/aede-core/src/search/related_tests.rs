use super::*;
use crate::{model, search::catalogue, user::UserData};

fn library() -> model::Catalog {
    model::build(
        [
            ("Paper Boats", "Strange Harbour", "Mira Holt"),
            ("Slow Lantern", "Strange Harbour", "Mira Holt"),
            ("Harbour Lights", "A Hundred Songs", "Various Hands"),
            ("Love", "Quiet Rooms", "Bjørn Ålund"),
        ]
        .into_iter()
        .enumerate()
        .map(|(index, (title, album, artist))| {
            model::tests::track(
                &format!("/music/{album}/{index}.flac"),
                &[("title", title), ("album", album), ("artist", artist)],
                1000,
            )
        })
        .collect(),
        vec!["/music".into()],
        42,
        &[],
    )
}

fn found(value: &str) -> (Vec<String>, Vec<String>, Vec<String>) {
    let (catalog, data) = (library(), UserData::default());
    let context = Context::new(&catalog, &data, "alice");
    let rows = related(&context, value, &catalogue(&context, value));
    (
        rows.artists
            .iter()
            .map(|id| catalog.artist(*id).unwrap().name.clone())
            .collect(),
        rows.albums
            .iter()
            .map(|id| catalog.release(*id).unwrap().title.clone())
            .collect(),
        rows.tracks
            .iter()
            .map(|id| catalog.track(*id).unwrap().title.clone())
            .collect(),
    )
}

#[test]
fn words_match_across_artist_and_title_in_any_order_and_case() {
    for value in ["holt strange", "STRANGE Holt", "harbour mira", "hol stran"] {
        let (artists, albums, _) = found(value);
        assert_eq!(albums, ["Strange Harbour"], "{value}");
        assert!(artists.is_empty(), "{value}");
    }
    let (_, albums, tracks) = found("mira lantern");
    assert_eq!(tracks, ["Slow Lantern"]);
    assert!(albums.is_empty(), "an album needs a word of its own title");
    assert_eq!(found("alund love").2, ["Love"]);
}

#[test]
fn a_spelling_mistake_is_tolerated_only_when_nothing_else_is_found() {
    for value in ["harbuor", "harbor", "strnage harbour", "harbourr"] {
        assert!(
            found(value).1.contains(&"Strange Harbour".to_owned()),
            "{value}"
        );
    }
    assert_eq!(found("miraa holt").0, ["Mira Holt"]);
    // Literal results exist: no near miss may be added to them.
    let (artists, albums, tracks) = found("harbour");
    assert!(artists.is_empty() && albums.is_empty() && tracks.is_empty());
    // Too short to call a mistake, or simply unrelated.
    for value in ["lave", "zzzzzz", "?", "   ", "holt nowhere"] {
        let (artists, albums, tracks) = found(value);
        assert!(
            artists.is_empty() && albums.is_empty() && tracks.is_empty(),
            "{value}"
        );
    }
}

#[test]
fn distance_counts_each_kind_of_typing_mistake_once() {
    for (wanted, word, expected) in [
        ("strange", "strange", Some(0)),
        ("strnage", "strange", Some(1)),
        ("srange", "strange", Some(1)),
        ("strannge", "strange", Some(1)),
        ("strunge", "strange", Some(1)),
        ("strange", "st", None),
    ] {
        assert_eq!(distance(wanted, word, 2), expected, "{wanted} {word}");
    }
}
