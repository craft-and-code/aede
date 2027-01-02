//! Tests for [`super`], split out of `coverart.rs`.
//!
//! The fixture below is the shape the real service answers with — its keys
//! were read off a live response rather than assumed, which is not true of
//! every module in this crate and is worth saying where it is.

use super::*;
use crate::json::parse;

#[path = "coverart_test_support.rs"]
mod test_support;
use test_support::{ImageFolder, JPEG, PNG};

#[test]
fn m1_audit_directories_cannot_count_as_existing_or_completed_images() {
    let mut admitted = Vec::new();
    for (kind, position) in [
        (Kind::Front, (0, 1)),
        (Kind::Logo, (0, 1)),
        (Kind::Artist, (0, 1)),
        (Kind::Banner, (0, 1)),
        (Kind::Booklet, (0, 2)),
        (Kind::Media, (1, 3)),
    ] {
        let temporary = ImageFolder::new();
        let destination = temporary
            .path()
            .join(image_name(kind, "png", position.0, position.1));
        std::fs::create_dir(&destination).unwrap();
        let retained = destination.join("unrelated.txt");
        std::fs::write(&retained, b"retained directory contents").unwrap();
        if exists_image(temporary.path(), kind, position) {
            admitted.push(format!("{kind:?}: directory counted as an image"));
        }
        if write_image(temporary.path(), kind, position, PNG).is_ok() {
            admitted.push(format!("{kind:?}: directory counted as a completed write"));
        }
        assert!(destination.is_dir());
        assert_eq!(
            std::fs::read(retained).unwrap(),
            b"retained directory contents"
        );
        assert!(
            !temporary
                .path()
                .join(image_name(kind, "jpg", position.0, position.1))
                .exists()
        );
    }
    assert!(
        admitted.is_empty(),
        "non-image destinations admitted: {admitted:?}"
    );
}

#[test]
fn artwork_asset_identifiers_and_existing_directories_stay_inside_the_cache() {
    use crate::model::EntityKind;
    for (kind, family, image_kind) in [
        (EntityKind::Artist, "artists", Kind::Artist),
        (EntityKind::Label, "labels", Kind::Logo),
    ] {
        let temporary = ImageFolder::new();
        let data = temporary.path().join("data");
        let outside = temporary.path().join("outside");
        for identifier in [
            outside.to_str().unwrap(),
            "../outside",
            r"..\outside",
            "a/b",
            r"a\b",
            ".",
            "..",
            "",
            "nul\0identifier",
        ] {
            assert!(asset_destination(&data, kind, identifier).is_none());
        }
        assert!(!data.exists());
        assert!(!outside.exists());
        let expected = data.join("assets").join(family).join("opaque-id");
        assert_eq!(
            asset_destination(&data, kind, "opaque-id"),
            Some(expected.clone())
        );
        assert!(matches!(
            write_image(&expected, image_kind, (0, 1), PNG),
            Ok(Written::New(_))
        ));
        assert_eq!(asset_destination(&data, kind, "opaque-id"), Some(expected));
        assert!(asset_destination(&data, EntityKind::Release, "opaque-id").is_none());

        let blocked = temporary.path().join("blocked");
        std::fs::create_dir(&blocked).unwrap();
        std::fs::write(blocked.join("assets"), b"unrelated file").unwrap();
        assert!(asset_destination(&blocked, kind, "opaque-id").is_none());
        assert_eq!(
            std::fs::read(blocked.join("assets")).unwrap(),
            b"unrelated file"
        );

        #[cfg(unix)]
        for linked_component in [
            std::path::PathBuf::from("assets"),
            std::path::PathBuf::from("assets").join(family),
            std::path::PathBuf::from("assets")
                .join(family)
                .join("opaque-id"),
        ] {
            let linked = ImageFolder::new();
            let outside = linked.path().join("outside");
            std::fs::create_dir(&outside).unwrap();
            let data = linked.path().join("data");
            let alias = data.join(linked_component);
            std::fs::create_dir_all(alias.parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(&outside, &alias).unwrap();
            assert!(asset_destination(&data, kind, "opaque-id").is_none());
            assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
        }
    }
}

#[test]
fn truncated_images_are_refused_before_any_folder_or_file_is_created() {
    let temporary = ImageFolder::new();
    let folder = temporary.path().join("not-created");
    for bytes in [&JPEG[..JPEG.len() - 2], &PNG[..PNG.len() - 12]] {
        assert!(write_image(&folder, Kind::Front, (0, 1), bytes).is_err());
        assert!(!folder.exists(), "an invalid download leaves no output");
    }
}

#[test]
fn corrupt_image_data_cannot_replace_a_picture_that_is_already_on_disk() {
    let temporary = ImageFolder::new();
    let existing = temporary.path().join("cover.png");
    std::fs::write(&existing, PNG).expect("an existing picture");
    let mut corrupt = PNG.to_vec();
    corrupt[45] ^= 1;
    assert!(write_image(temporary.path(), Kind::Front, (0, 1), &corrupt).is_err());
    assert_eq!(std::fs::read(existing).expect("still present"), PNG);
}

#[test]
fn a_malformed_index_is_not_a_verified_absence_of_artwork() {
    for body in [
        r#"{}"#,
        r#"{"images":{}}"#,
        r#"{"images":[{}]}"#,
        r#"{"images":[null]}"#,
    ] {
        assert!(validate_index(&json(body)).is_err(), "{body}");
    }
    assert!(validate_index(&json(INDEX)).is_ok());
    assert!(validate_index(&json(r#"{"images":[]}"#)).is_ok());
}

#[test]
fn unreadable_artwork_classification_is_not_a_completed_index() {
    // Mutations of the documented CAA index shape must not become negative receipts.
    for fields in [
        r#""front":null"#,
        r#""front":"true""#,
        r#""front":1"#,
        r#""types":null"#,
        r#""types":{}"#,
        r#""types":[null]"#,
        r#""types":["Front",null]"#,
        r#""approved":"true","front":true"#,
    ] {
        let body = format!(
            r#"{{"images":[{{"image":"https://coverartarchive.org/x/222.jpg",{fields}}}]}}"#
        );
        assert!(validate_index(&json(&body)).is_err(), "{body}");
    }
    for fields in [
        "",
        r#", "front":false, "types":[]"#,
        r#", "types":["Future type"]"#,
    ] {
        let body = format!(
            r#"{{"images":[{{"image":"https://coverartarchive.org/x/222.jpg"{fields}}}]}}"#
        );
        assert!(validate_index(&json(&body)).is_ok(), "{body}");
    }
}

/// An index as `coverartarchive.org/release-group/<mbid>` answers.
///
/// Abbreviated: the real document repeats the same keys per image, and a
/// fixture reproducing all of them would hide what is being asserted.
const INDEX: &str = r#"{
  "images": [
    { "id": 111, "front": false, "back": true, "approved": true,
      "types": ["Back"], "image": "https://coverartarchive.org/x/111.jpg",
      "thumbnails": { "250": "…/111-250.jpg", "500": "…/111-500.jpg",
                      "1200": "…/111-1200.jpg" } },
    { "id": 222, "front": true, "back": false, "approved": true,
      "types": ["Front"], "image": "https://coverartarchive.org/x/222.jpg",
      "thumbnails": { "250": "https://coverartarchive.org/x/222-250.jpg",
                      "500": "https://coverartarchive.org/x/222-500.jpg",
                      "1200": "https://coverartarchive.org/x/222-1200.jpg",
                      "small": "…", "large": "…" } }
  ],
  "release": "https://musicbrainz.org/release/956fbc58"
}"#;

fn json(text: &str) -> crate::json::Json {
    parse(text).expect("the fixture is valid JSON")
}

#[test]
fn m1_audit_archive_images_with_supported_thumbnails_survive_other_requested_sizes() {
    let response = json(
        r#"{"images":[
        {"types":["Booklet"],"image":" \t","thumbnails":{"1200":"https://example.test/booklet-1200.jpg","500":" \t","250":"https://example.test/booklet-250.jpg"}},
        {"front":true,"approved":true,"image":null,"thumbnails":{"1200":" \t","500":"https://example.test/front-500.jpg","250":"https://example.test/front-250.jpg"}},
        {"front":true,"approved":false,"image":"https://example.test/unapproved-original.jpg"}
    ]}"#,
    );
    assert!(
        validate_index(&response).is_ok(),
        "supported thumbnails establish real images"
    );
    let variants = front_variants(&response, Size::Thumbnail(500));
    assert_eq!(
        variants
            .iter()
            .map(|front| front.url.as_str())
            .collect::<Vec<_>>(),
        [
            "https://example.test/front-500.jpg",
            "https://example.test/front-250.jpg",
            "https://example.test/unapproved-original.jpg",
        ],
        "fallback tries each size of the approved front before the other front"
    );
    for (asked, front_width, booklet_width) in [
        (Size::Original, 500, 1200),
        (Size::Thumbnail(1200), 500, 1200),
        (Size::Thumbnail(500), 500, 1200),
        (Size::Thumbnail(250), 250, 250),
    ] {
        let selected = front(&response, asked).expect("the approved front remains usable");
        assert_eq!(
            selected.url,
            format!("https://example.test/front-{front_width}.jpg")
        );
        assert_eq!(selected.size, Size::Thumbnail(front_width));
        let selected = images(&response, asked);
        assert_eq!(
            selected.iter().map(|(kind, _)| *kind).collect::<Vec<_>>(),
            [Kind::Front, Kind::Front, Kind::Booklet]
        );
        assert_eq!(
            selected[0].1.url,
            format!("https://example.test/front-{front_width}.jpg")
        );
        assert_eq!(
            selected[2].1.url,
            format!("https://example.test/booklet-{booklet_width}.jpg")
        );
        assert_eq!(selected[2].1.size, Size::Thumbnail(booklet_width));
    }
    let original = json(
        r#"{"images":[{"front":true,"image":"https://example.test/original.jpg","thumbnails":{"1200":" \t","500":"https://example.test/500.jpg"}}]}"#,
    );
    assert_eq!(
        front(&original, Size::Thumbnail(1200)),
        Some(Front {
            url: "https://example.test/original.jpg".into(),
            size: Size::Original
        })
    );
    let blank = json(
        r#"{"images":[{"front":true,"image":" \t","thumbnails":{"1200":" \t","500":"","250":"\n"}}]}"#,
    );
    assert!(validate_index(&blank).is_err());
    assert_eq!(front(&blank, Size::Original), None);
    assert!(images(&blank, Size::Thumbnail(1200)).is_empty());
}

#[test]
fn a_front_tag_after_another_type_still_places_the_image_beside_the_music() {
    for front_type in ["Front", " fRoNt "] {
        let doc = json(&format!(
            r#"{{"images":[{{"front":false,"types":["Booklet","{front_type}"],"image":"https://x/front.jpg"}}]}}"#
        ));
        validate_index(&doc).unwrap();
        assert_eq!(images(&doc, Size::Original)[0].0, Kind::Front);
        assert_eq!(
            front(&doc, Size::Original).expect("front").url,
            "https://x/front.jpg"
        );
    }
}

#[test]
fn a_front_without_a_download_address_does_not_hide_the_other_covers() {
    let doc = json(
        r#"{"images":[
          {"front":true,"approved":true,"image":""},
          {"front":true,"approved":false,"image":"https://x/front.jpg"}
        ]}"#,
    );
    assert_eq!(
        front(&doc, Size::Original).expect("usable front").url,
        "https://x/front.jpg"
    );
}

#[test]
fn the_front_image_is_chosen_and_the_back_is_not() {
    let found = front(&json(INDEX), Size::Thumbnail(1200)).expect("a front image");
    assert_eq!(found.url, "https://coverartarchive.org/x/222-1200.jpg");
    assert_eq!(found.size, Size::Thumbnail(1200));

    let original = front(&json(INDEX), Size::Original).expect("a front image");
    assert_eq!(original.url, "https://coverartarchive.org/x/222.jpg");
    assert_eq!(original.size, Size::Original);
}

#[test]
fn an_image_marked_front_only_in_its_types_is_still_the_front() {
    // Both fields are filled by editors, and an image set in one and not the
    // other is common enough that reading only `front` leaves records looking
    // as though they have no cover at all.
    let doc = json(
        r#"{"images":[{"id":1,"types":["Front"],
             "image":"https://coverartarchive.org/x/1.jpg","thumbnails":{}}]}"#,
    );
    assert_eq!(
        front(&doc, Size::Thumbnail(500)).map(|f| f.url),
        Some("https://coverartarchive.org/x/1.jpg".to_string()),
        "and with no thumbnail of that width, the original stands in"
    );
}

#[test]
fn a_missing_thumbnail_falls_back_rather_than_answering_nothing() {
    // A width absent from the answer must not look like a record with no
    // artwork: those are two different things, and the second is the one this
    // whole pass exists to find.
    let doc = json(
        r#"{"images":[{"front":true,"image":"https://coverartarchive.org/x/9.jpg",
             "thumbnails":{"250":"https://coverartarchive.org/x/9-250.jpg"}}]}"#,
    );
    let found = front(&doc, Size::Thumbnail(1200)).expect("a front image");
    assert_eq!(found.url, "https://coverartarchive.org/x/9.jpg");
    assert_eq!(
        found.size,
        Size::Original,
        "and it says what it actually got, rather than what was asked"
    );
}

#[test]
fn an_approved_image_wins_over_one_nobody_has_looked_at() {
    // Anyone may upload; `approved` is an editor having looked.
    let doc = json(
        r#"{"images":[
             {"front":true,"approved":false,"image":"https://x/unchecked.jpg","thumbnails":{}},
             {"front":true,"approved":true,"image":"https://x/checked.jpg","thumbnails":{}}]}"#,
    );
    assert_eq!(
        front(&doc, Size::Original).map(|f| f.url),
        Some("https://x/checked.jpg".to_string())
    );

    // But an unapproved cover is still a cover, and better than none.
    let only_unapproved = json(
        r#"{"images":[{"front":true,"approved":false,
             "image":"https://x/unchecked.jpg","thumbnails":{}}]}"#,
    );
    assert!(front(&only_unapproved, Size::Original).is_some());
}

#[test]
fn a_record_with_no_front_image_answers_nothing() {
    for body in [
        r#"{"images":[]}"#,
        r#"{"images":[{"back":true,"types":["Back"],"image":"https://x/b.jpg"}]}"#,
        r#"{"release":"https://musicbrainz.org/release/x"}"#,
        // A front image with no address is not an address.
        r#"{"images":[{"front":true,"thumbnails":{}}]}"#,
    ] {
        assert_eq!(front(&json(body), Size::Original), None, "body: {body}");
    }
}

#[test]
fn only_bytes_that_are_actually_an_image_are_written() {
    // The guard that matters most in this whole pass: a download that went
    // wrong — a redirect to an error page, a truncated transfer — arrives as
    // bytes like any other, and writing them into a music folder as `cover.jpg`
    // is silent corruption nobody notices for months.
    assert_eq!(image_kind(&[0xFF, 0xD8, 0xFF, 0xE0, 0x00]), Some("jpg"));
    assert_eq!(
        image_kind(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00]),
        Some("png")
    );
    for refused in [
        &b"<!DOCTYPE html><html>Not Found"[..],
        &b"{\"error\":\"no such release\"}"[..],
        &b""[..],
        &b"\xFF\xD8"[..],
        &b"GIF89a"[..],
    ] {
        assert_eq!(image_kind(refused), None, "refused: {refused:?}");
    }
}

#[test]
fn a_size_is_one_the_archive_actually_generates() {
    assert_eq!(Size::parse("1200"), Some(Size::Thumbnail(1200)));
    assert_eq!(Size::parse("500"), Some(Size::Thumbnail(500)));
    assert_eq!(Size::parse("250"), Some(Size::Thumbnail(250)));
    assert_eq!(Size::parse(" Original "), Some(Size::Original));
    // A width nobody generates would be asked for, missed, and quietly fall
    // back — so it is refused where the message can say what there is.
    for unusable in ["800", "1000", "big", "", "0"] {
        assert_eq!(Size::parse(unusable), None, "unusable: {unusable}");
    }
}

#[test]
fn the_file_is_named_what_the_scanner_already_looks_for() {
    // Nothing registers the written file anywhere: the next scan discovers it
    // exactly as it would one the user had put there by hand.
    assert_eq!(file_name("jpg"), "cover.jpg");
    assert_eq!(file_name("png"), "cover.png");
}

#[test]
fn a_kind_survives_the_round_trip_through_the_word_a_source_uses() {
    for (word, kind) in [
        ("Front", Kind::Front),
        ("back", Kind::Back),
        ("Booklet", Kind::Booklet),
        ("Medium", Kind::Media),
        ("media", Kind::Media),
        ("Artist", Kind::Artist),
    ] {
        assert_eq!(Kind::parse(word), kind, "word: {word}");
    }
    // An image nobody classified is still an image: losing it because the
    // label was unfamiliar would be a strange way to fail.
    for unknown in ["Sticker", "", "Raw", "Poster"] {
        assert_eq!(Kind::parse(unknown), Kind::Other, "unknown: {unknown}");
    }
    // The front is spelt `cover`, because that is the name every player and
    // this program's own scanner look for first.
    assert_eq!(Kind::Front.stem(), "cover");
    assert_eq!(file_name("jpg"), format!("{}.jpg", Kind::Front.stem()));
}

#[test]
fn a_lone_image_is_not_numbered_and_a_set_of_them_is() {
    // `booklet-01.jpg` on its own reads as a page torn out of something.
    assert_eq!(image_name(Kind::Back, "jpg", 0, 1), "back.jpg");
    assert_eq!(image_name(Kind::Back, "png", 0, 0), "back.png");
    assert_eq!(image_name(Kind::Booklet, "jpg", 0, 3), "booklet-01.jpg");
    assert_eq!(image_name(Kind::Booklet, "jpg", 2, 3), "booklet-03.jpg");
    // Two digits, so that ten pages sort after nine rather than between one
    // and two in every file manager there is.
    assert_eq!(image_name(Kind::Booklet, "jpg", 9, 12), "booklet-10.jpg");
}

#[test]
fn each_image_is_numbered_within_its_own_kind() {
    // The numbering a downloaded booklet and an extracted one must share: it
    // is worked out in one place precisely so they cannot drift apart.
    let kinds = [
        Kind::Back,
        Kind::Booklet,
        Kind::Booklet,
        Kind::Media,
        Kind::Booklet,
    ];
    assert_eq!(
        positions(&kinds),
        vec![(0, 1), (0, 3), (1, 3), (0, 1), (2, 3)]
    );
    assert!(positions(&[]).is_empty());

    // Which gives: one back, three numbered booklet pages, one disc label.
    let names: Vec<String> = kinds
        .iter()
        .zip(positions(&kinds))
        .map(|(kind, (index, of))| image_name(*kind, "jpg", index, of))
        .collect();
    assert_eq!(
        names,
        [
            "back.jpg",
            "booklet-01.jpg",
            "booklet-02.jpg",
            "media.jpg",
            "booklet-03.jpg"
        ]
    );
}

#[test]
fn every_image_of_an_index_comes_back_with_what_it_is_of() {
    let all = images(&json(INDEX), Size::Thumbnail(1200));
    // The front first, whatever order the archive listed them in: it is the
    // one image the rest of the program cares about.
    assert_eq!(
        all.iter().map(|(kind, _)| *kind).collect::<Vec<_>>(),
        vec![Kind::Front, Kind::Back]
    );
    assert_eq!(all[0].1.url, "https://coverartarchive.org/x/222-1200.jpg");
    assert_eq!(all[1].1.url, "…/111-1200.jpg");

    // An image with no address at all is not an address, and is left out
    // rather than carried along as an empty one.
    let doc = json(
        r#"{"images":[{"types":["Booklet"],"thumbnails":{}},
             {"types":["Booklet"],"image":"https://x/2.jpg","thumbnails":{}}]}"#,
    );
    let some = images(&doc, Size::Original);
    assert_eq!(some.len(), 1);
    assert_eq!(some[0].0, Kind::Booklet);

    assert!(images(&json(r#"{"release":"https://x"}"#), Size::Original).is_empty());
}

#[test]
fn unknown_classifications_do_not_hide_booklet_and_back_types() {
    let index = json(
        r#"{"images":[
            {"types":["Other","Booklet"],"image":"https://x/page.jpg"},
            {"types":["Sticker"," Back ","Booklet"],"image":"https://x/back.jpg"},
            {"types":["Raw","Sticker"],"image":"https://x/untagged.jpg"}
        ]}"#,
    );
    validate_index(&index).unwrap();
    let kinds: Vec<_> = images(&index, Size::Original)
        .into_iter()
        .map(|(kind, _)| kind)
        .collect();
    assert_eq!(kinds, [Kind::Booklet, Kind::Back, Kind::Other]);
}

#[test]
fn what_is_not_the_cover_goes_one_level_down() {
    // The whole reason the subfolder exists: `scan::cover_in` takes any image
    // in a folder for a candidate cover, so a `back.jpg` beside the music
    // would become the album's artwork — the wrong picture, and one nothing
    // would ever look at again.
    let folder = std::path::Path::new("/music/Nirvana/Nevermind");
    assert_eq!(extras_in(folder), folder.join(EXTRAS));
    assert_ne!(EXTRAS, "");
}

#[test]
fn the_other_images_are_written_into_a_folder_that_did_not_exist() {
    let dir = ImageFolder::new();
    let into = extras_in(dir.path());
    let jpeg = JPEG;

    // The subfolder is made on the way, because it will not be there the
    // first time and the caller should not have to know that.
    let first = write_image(&into, Kind::Booklet, (0, 2), jpeg).expect("written");
    assert_eq!(first, Written::New(into.join("booklet-01.jpg")));
    assert!(into.is_dir());

    // A second run says the file is already there — which is not a failure,
    // and must not be counted as one: running twice over a library would
    // otherwise report every folder as an error for having worked.
    let again = write_image(&into, Kind::Booklet, (0, 2), jpeg).expect("not an error");
    assert_eq!(again, Written::Already(into.join("booklet-01.jpg")));
    assert_eq!(
        std::fs::read(into.join("booklet-01.jpg")).expect("read"),
        jpeg
    );

    // And the sniff guard is the same one, in the same place.
    assert!(write_image(&into, Kind::Back, (0, 1), b"<!DOCTYPE html>").is_err());
    assert!(!into.join("back.jpg").exists());
}

#[test]
fn exists_beside_finds_either_extension_write_image_can_produce() {
    let folder = ImageFolder::new();
    let dir = folder.path();
    let jpeg = JPEG;
    let png = PNG;

    // Nothing written yet: not there under either name.
    assert!(!exists_beside(dir, Kind::Banner));

    write_image(dir, Kind::Banner, (0, 1), jpeg).expect("written");
    assert!(exists_beside(dir, Kind::Banner));

    // A different kind at the same stem's neighbour does not count.
    assert!(!exists_beside(dir, Kind::Logo));
    write_image(dir, Kind::Logo, (0, 1), png).expect("written");
    assert!(exists_beside(dir, Kind::Logo));
}

#[test]
fn existing_numbered_images_are_found_under_either_supported_extension() {
    let folder = ImageFolder::new();
    let dir = folder.path();
    let jpeg = JPEG;
    let png = PNG;
    write_image(dir, Kind::Booklet, (0, 2), jpeg).expect("first page");
    assert!(exists_image(dir, Kind::Booklet, (0, 2)));
    assert!(!exists_image(dir, Kind::Booklet, (1, 2)));
    assert!(!exists_image(dir, Kind::Booklet, (0, 1)));
    write_image(dir, Kind::Booklet, (1, 2), png).expect("second page");
    assert!(exists_image(dir, Kind::Booklet, (1, 2)));
}

#[test]
fn writing_a_numbered_image_reuses_an_existing_page_in_the_other_format() {
    let folder = ImageFolder::new();
    let dir = folder.path();
    for (index, original_format, original, alternate_format, alternate) in
        [(0, "jpg", JPEG, "png", PNG), (1, "png", PNG, "jpg", JPEG)]
    {
        let position = (index, 2);
        let existing = dir.join(image_name(Kind::Booklet, original_format, index, 2));
        let duplicate = dir.join(image_name(Kind::Booklet, alternate_format, index, 2));
        assert_eq!(
            write_image(dir, Kind::Booklet, position, original).unwrap(),
            Written::New(existing.clone())
        );
        assert_eq!(
            write_image(dir, Kind::Booklet, position, alternate).unwrap(),
            Written::Already(existing.clone())
        );
        assert_eq!(std::fs::read(existing).unwrap(), original);
        assert!(!duplicate.exists());
    }
}

#[test]
fn nothing_but_an_image_reaches_a_music_folder() {
    let folder = ImageFolder::new();
    let dir = folder.path();

    // Not an image: refused, and the folder is left as it was.
    assert!(write_beside(dir, b"<!DOCTYPE html>Not Found").is_err());
    assert!(!dir.join("cover.jpg").exists());
    assert!(!dir.join("cover.png").exists());

    // An image: written, under the name that says what it is.
    let jpeg = JPEG;
    let path = write_beside(dir, jpeg).expect("written");
    assert_eq!(path.file_name().and_then(|n| n.to_str()), Some("cover.jpg"));
    assert_eq!(std::fs::read(&path).expect("readable"), jpeg);

    // And never twice. There is no flag anywhere that makes this overwrite.
    assert!(write_beside(dir, jpeg).is_err());
}

#[test]
fn a_folder_never_ends_up_with_two_covers() {
    // The hole this closes: extraction writes `cover.png`, a download writes
    // `cover.jpg`, neither sees the other because each only checks the name it
    // is about to write — and both rank as the album's cover, so which one a
    // player shows is anybody's guess. It was the 1200 px download over the
    // full-size picture that had been inside the files all along.
    let folder = ImageFolder::new();
    let dir = folder.path();

    let png = PNG;
    let jpeg = JPEG;
    write_beside(dir, png).expect("the first one is written");

    let refused = write_beside(dir, jpeg).expect_err("and the second is not");
    assert!(refused.contains("already the cover"), "{refused}");
    assert!(!dir.join("cover.jpg").exists());

    // Any name the scanner would take as a cover counts, not only `cover.*`:
    // the question asked is the scanner's own.
    let other_folder = ImageFolder::new();
    let other = other_folder.path();
    std::fs::write(other.join("folder.jpg"), jpeg).expect("written");
    assert!(write_beside(other, png).is_err());
    assert!(!other.join("cover.png").exists());

    // The images that are not the cover are untouched by this: they live in
    // their own folder, where the first one written must not block the rest.
    let into = extras_in(dir);
    assert!(matches!(
        write_image(&into, Kind::Back, (0, 1), jpeg),
        Ok(Written::New(_))
    ));
    assert!(matches!(
        write_image(&into, Kind::Booklet, (0, 1), jpeg),
        Ok(Written::New(_))
    ));
}

#[test]
fn overlarge_artwork_keeps_the_archive_size_hint_without_publishing() {
    let dir = ImageFolder::new();
    let mut oversized = PNG.to_vec();
    oversized[16..20].copy_from_slice(&8193_u32.to_be_bytes());
    let message = render_image(&oversized, Some(250)).unwrap_err();
    assert!(
        message.contains("choose a smaller Cover Art Archive --size"),
        "{message}"
    );
    assert_eq!(
        write_image(dir.path(), Kind::Front, (0, 1), &oversized),
        Err(format!("{message}, so nothing was written"))
    );
    assert!(
        !write_image(dir.path(), Kind::Front, (0, 1), b"bad")
            .unwrap_err()
            .contains("--size")
    );
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn only_a_folder_that_bears_the_artists_name_is_theirs() {
    use crate::model::{Catalog, Release};
    let catalog = Catalog {
        roots: vec!["/music".into()],
        ..Default::default()
    };
    let found = |artist: &str, folders: &[&str]| {
        let releases: Vec<_> = folders
            .iter()
            .map(|folder| Release {
                folder: (*folder).into(),
                ..Default::default()
            })
            .collect();
        named_artist_folder(&catalog, artist, &releases.iter().collect::<Vec<_>>())
            .map(|folder| folder.to_string_lossy().into_owned())
    };
    let own = |folder: &str| Some(folder.to_string());
    assert_eq!(found("U2", &["/music/U2/October"]), own("/music/U2"));
    // Shelves inside the artist's folder, and albums filed elsewhere too.
    assert_eq!(
        found(
            "Example Band",
            &["/music/Video/Live", "/music/example band/Studio/1973"]
        ),
        own("/music/example band")
    );
    assert_eq!(
        found("AC/DC", &["/music/Rock/AC-DC/Album"]),
        own("/music/Rock/AC-DC")
    );
    for name in ["The Examples", "Examples"] {
        for folder in ["The Examples", "Examples, The", "Examples"] {
            assert!(found(name, &[&format!("/music/{folder}/Album")]).is_some());
        }
    }
    assert_eq!(found("Example Band", &["/music/Rock/Album"]), None);
    assert_eq!(
        found(
            "Example Band",
            &[
                "/music/Rock/Example Band/First",
                "/music/Live/Example Band/Second"
            ]
        ),
        None
    );
    assert_eq!(found("Music", &["/music/Album"]), None);
    assert_eq!(
        found("Album", &["/music/Rock/Album"]),
        None,
        "an album's own folder"
    );
    assert_eq!(found("U2", &["/elsewhere/U2/October"]), None);
    assert_eq!(found("???", &["/music/!!!/Album"]), None);
}
