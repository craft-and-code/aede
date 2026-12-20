//! Tests for [`super`], split out of `fanarttv.rs`.
//!
//! The fixture follows the shape published on
//! <https://fanart.tv/api-docs/api-v3>. These offline fixtures cover ranking,
//! identity and query construction independently of a live application key.

use super::*;
use crate::json::parse;

fn json(text: &str) -> Json {
    parse(text).expect("the fixture is valid JSON")
}

#[test]
fn m1_audit_fanart_responses_and_album_pools_use_musicbrainz_uuid_identity() {
    let artist = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let label = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    let group = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
    let different = "dddddddd-dddd-4ddd-8ddd-dddddddddddd";
    for (asked, supplied) in [(false, true), (true, false)] {
        let spelling = |id: &str, upper: bool| match upper {
            true => id.to_ascii_uppercase(),
            false => id.to_string(),
        };
        let response = json(&format!(
            r#"{{"mbid_id":"{}","albums":[{{"release_group_id":"{}","albumcover":[{{"url":"https://example.test/cover.png"}}],"cdart":[{{"disc":"2","url":"https://example.test/disc.png"}}]}}]}}"#,
            spelling(artist, supplied),
            spelling(group, supplied),
        ));
        let before = response.clone();
        assert!(artist_response(&response, &spelling(artist, asked)).is_ok());
        assert!(artist_response(&response, different).is_err());
        let artwork = album_artwork(&response, &spelling(group, asked))
            .expect("the same MusicBrainz group retains its available artwork");
        assert_eq!(
            artwork.cover.as_deref(),
            Some("https://example.test/cover.png")
        );
        assert_eq!(artwork.discs, [(2, "https://example.test/disc.png".into())]);
        assert!(album_artwork(&response, different).is_none());
        assert_eq!(
            response, before,
            "comparison preserves supplied identifiers"
        );

        let response = json(&format!(
            r#"{{"id":"{}","musiclabel":[{{"url":"https://example.test/label.png"}}]}}"#,
            spelling(label, supplied)
        ));
        assert_eq!(
            checked_label_logo_url(&response, &spelling(label, asked)),
            Ok(Some("https://example.test/label.png".into()))
        );
        assert!(checked_label_logo_url(&response, different).is_err());
    }
    assert!(artist_response(&json(r#"{"mbid_id":"legacy-ID"}"#), "legacy-id").is_err());
    assert!(label_response(&json(r#"{"id":"legacy-ID"}"#), "legacy-id").is_err());
    assert!(
        album_artwork(
            &json(r#"{"albums":[{"release_group_id":"legacy-ID"}]}"#),
            "legacy-id"
        )
        .is_none()
    );
}

#[test]
fn m1_audit_unreadable_fanart_album_selectors_cannot_complete_an_artist_answer() {
    let artist = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let wanted_group = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    for unusable in [
        "truncated-group",
        "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbg",
        "https://musicbrainz.org/release-group/bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
    ] {
        let response = json(&format!(
            r#"{{"mbid_id":"{artist}","albums":[{{"release_group_id":"{unusable}","albumcover":[],"cdart":[]}}]}}"#
        ));
        assert!(
            artist_response(&response, artist).is_err(),
            "an unreadable pool selector cannot prove that {wanted_group} is absent: {unusable}"
        );
    }
    for other in [
        "cccccccc-cccc-4ccc-8ccc-cccccccccccc",
        "CCCCCCCC-CCCC-4CCC-8CCC-CCCCCCCCCCCC",
    ] {
        let response = json(&format!(
            r#"{{"mbid_id":"{artist}","albums":[{{"release_group_id":"{other}","albumcover":[],"cdart":[]}}]}}"#
        ));
        assert!(
            artist_response(&response, artist).is_ok(),
            "a readable different group is a real answer"
        );
        assert!(album_artwork(&response, wanted_group).is_none());
    }
    let opaque = json(
        r#"{"albums":[{"release_group_id":"opaque-legacy-group","albumcover":[{"url":"https://example.test/legacy.png"}]}]}"#,
    );
    assert_eq!(
        album_artwork(&opaque, "opaque-legacy-group")
            .unwrap()
            .cover
            .as_deref(),
        Some("https://example.test/legacy.png")
    );
    assert!(album_artwork(&opaque, "OPAQUE-LEGACY-GROUP").is_none());
}

#[test]
fn identifiers_and_keys_cannot_add_query_or_path_components() {
    let expected = "artist%2Fid%3Fother%3D1?api_key=key%26secret%3Dvalue%23fragment";
    assert_eq!(
        lookup_url("artist/id?other=1", "key&secret=value#fragment"),
        format!("{WEB_SERVICE}/{expected}")
    );
    assert_eq!(
        label_lookup_url("artist/id?other=1", "key&secret=value#fragment"),
        format!("{WEB_SERVICE}/labels/{expected}")
    );
}

/// Two thumbs, the more liked one first in the answer — the sort must not be
/// mistaken for "as given".
const ANSWER: &str = r#"{
  "name": "Ozzy Osbourne",
  "mbid_id": "8aa5b65a-5b3c-4029-92bf-47a544356934",
  "artistthumb": [
    { "id": "1", "url": "https://assets.fanart.tv/fanart/music/ozzy/thumb-a.jpg",
      "likes": "12" },
    { "id": "2", "url": "https://assets.fanart.tv/fanart/music/ozzy/thumb-b.jpg",
      "likes": "31" }
  ],
  "artistbackground": [
    { "id": "3", "url": "https://assets.fanart.tv/fanart/music/ozzy/bg.jpg",
      "likes": "99" }
  ]
}"#;

#[test]
fn the_most_liked_thumb_wins_whatever_order_the_answer_gave_them() {
    assert_eq!(
        portrait_url(&json(ANSWER)).as_deref(),
        Some("https://assets.fanart.tv/fanart/music/ozzy/thumb-b.jpg")
    );
}

#[test]
fn a_background_or_a_logo_is_never_answered_as_a_portrait() {
    // Only `artistthumb` names a portrait. An artist with backgrounds, logos
    // or banners but no thumb has, for this question, nothing — reusing a
    // backdrop as a portrait would answer a question nobody asked.
    let backdrop_only =
        json(r#"{"artistbackground":[{"id":"1","url":"https://x/bg.jpg","likes":"5"}]}"#);
    assert_eq!(portrait_url(&backdrop_only), None);
}

#[test]
fn no_thumb_at_all_is_none_not_an_error() {
    assert_eq!(portrait_url(&json(r#"{"name":"Nobody"}"#)), None);
}

#[test]
fn a_thumb_with_no_address_is_skipped_rather_than_answered_as_blank() {
    let blank_url = json(
        r#"{"artistthumb":[
            {"id":"1","url":"","likes":"50"},
            {"id":"2","url":"https://x/ok.jpg","likes":"1"}
        ]}"#,
    );
    assert_eq!(
        portrait_url(&blank_url).as_deref(),
        Some("https://x/ok.jpg")
    );
}

/// Two logos at each resolution, the more liked one first in the HD array —
/// the sort must not be mistaken for "as given", and a standard logo with far
/// more likes must still lose to any HD one.
const LOGO_ANSWER: &str = r#"{
  "name": "Ozzy Osbourne",
  "hdmusiclogo": [
    { "id": "1", "url": "https://assets.fanart.tv/fanart/music/ozzy/hd-logo-a.png",
      "likes": "4" },
    { "id": "2", "url": "https://assets.fanart.tv/fanart/music/ozzy/hd-logo-b.png",
      "likes": "9" }
  ],
  "musiclogo": [
    { "id": "3", "url": "https://assets.fanart.tv/fanart/music/ozzy/logo.png",
      "likes": "500" }
  ],
  "artistthumb": [
    { "id": "4", "url": "https://assets.fanart.tv/fanart/music/ozzy/thumb.jpg",
      "likes": "1" }
  ]
}"#;

#[test]
fn an_hd_logo_wins_over_a_standard_one_however_many_more_likes_it_has() {
    // musiclogo's 500 likes do not outrank hdmusiclogo's 9 — the two
    // fields are the same submissions at two resolutions, and HD is always
    // preferred when any exists.
    assert_eq!(
        logo_url(&json(LOGO_ANSWER)).as_deref(),
        Some("https://assets.fanart.tv/fanart/music/ozzy/hd-logo-b.png")
    );
}

#[test]
fn the_most_liked_hd_logo_wins_whatever_order_the_answer_gave_them() {
    // Isolated to hdmusiclogo alone, so this locks in the sort itself rather
    // than the HD-over-standard preference the previous test already covers.
    let hd_only = json(
        r#"{"hdmusiclogo":[
            {"id":"1","url":"https://x/hd-a.png","likes":"4"},
            {"id":"2","url":"https://x/hd-b.png","likes":"9"}
        ]}"#,
    );
    assert_eq!(logo_url(&hd_only).as_deref(), Some("https://x/hd-b.png"));
}

#[test]
fn a_standard_logo_is_used_only_when_no_hd_logo_exists() {
    let standard_only =
        json(r#"{"musiclogo":[{"id":"1","url":"https://x/logo.png","likes":"2"}]}"#);
    assert_eq!(
        logo_url(&standard_only).as_deref(),
        Some("https://x/logo.png")
    );
}

#[test]
fn a_thumb_or_background_is_never_answered_as_a_logo() {
    // Symmetric to `a_background_or_a_logo_is_never_answered_as_a_portrait`:
    // an artist with a portrait but no logo has, for this question, nothing.
    assert_eq!(logo_url(&json(ANSWER)), None);
}

#[test]
fn no_logo_at_all_is_none_not_an_error() {
    assert_eq!(logo_url(&json(r#"{"name":"Nobody"}"#)), None);
}

#[test]
fn a_logo_with_no_address_is_skipped_rather_than_answered_as_blank() {
    let blank_url = json(
        r#"{"hdmusiclogo":[
            {"id":"1","url":"","likes":"50"},
            {"id":"2","url":"https://x/ok.png","likes":"1"}
        ]}"#,
    );
    assert_eq!(logo_url(&blank_url).as_deref(), Some("https://x/ok.png"));
}

/// Two banners, the more liked one first in the answer — the same sort as
/// every other kind here.
const BANNER_ANSWER: &str = r#"{
  "name": "Ozzy Osbourne",
  "musicbanner": [
    { "id": "1", "url": "https://assets.fanart.tv/fanart/music/ozzy/banner-a.jpg",
      "likes": "3" },
    { "id": "2", "url": "https://assets.fanart.tv/fanart/music/ozzy/banner-b.jpg",
      "likes": "8" }
  ],
  "hdmusiclogo": [
    { "id": "3", "url": "https://assets.fanart.tv/fanart/music/ozzy/hd-logo.png",
      "likes": "1" }
  ]
}"#;

#[test]
fn the_most_liked_banner_wins_whatever_order_the_answer_gave_them() {
    assert_eq!(
        banner_url(&json(BANNER_ANSWER)).as_deref(),
        Some("https://assets.fanart.tv/fanart/music/ozzy/banner-b.jpg")
    );
}

#[test]
fn a_logo_or_a_thumb_is_never_answered_as_a_banner() {
    assert_eq!(banner_url(&json(ANSWER)), None);
    assert_eq!(banner_url(&json(LOGO_ANSWER)), None);
}

#[test]
fn no_banner_at_all_is_none_not_an_error() {
    assert_eq!(banner_url(&json(r#"{"name":"Nobody"}"#)), None);
}

#[test]
fn a_banner_with_no_address_is_skipped_rather_than_answered_as_blank() {
    let blank_url = json(
        r#"{"musicbanner":[
            {"id":"1","url":"","likes":"50"},
            {"id":"2","url":"https://x/ok.jpg","likes":"1"}
        ]}"#,
    );
    assert_eq!(banner_url(&blank_url).as_deref(), Some("https://x/ok.jpg"));
}

#[test]
fn a_4k_background_wins_over_a_more_liked_hd_background() {
    let response = json(
        r#"{
          "artist4kbackground":[{"url":"https://x/4k.jpg","likes":"1"}],
          "artistbackground":[{"url":"https://x/hd.jpg","likes":"999"}]
        }"#,
    );
    assert_eq!(
        background_url(&response).as_deref(),
        Some("https://x/4k.jpg")
    );
}

#[test]
fn an_hd_background_is_the_fallback_when_no_4k_image_exists() {
    let response = json(
        r#"{"artistbackground":[
          {"url":"https://x/a.jpg","likes":"2"},
          {"url":"https://x/b.jpg","likes":"8"}
        ]}"#,
    );
    assert_eq!(
        background_url(&response).as_deref(),
        Some("https://x/b.jpg")
    );
}

#[test]
fn cdart_disc_numbers_are_numeric_identities_and_malformed_numbers_remain_retryable() {
    let response = json(
        r#"{"mbid_id":"a1a1a1a1-1111-4111-8111-111111111111","albums":[{"release_group_id":"f6f6f6f6-6666-4666-8666-666666666666","cdart":[
            {"disc":"02","url":"https://x/less-liked.png","likes":"1"},
            {"disc":"2","url":"https://x/preferred.png","likes":"3"},
            {"disc":"4","url":"https://x/four.png","likes":"1"}
        ]}]}"#,
    );
    assert!(artist_response(&response, "a1a1a1a1-1111-4111-8111-111111111111").is_ok());
    assert_eq!(
        album_artwork(&response, "f6f6f6f6-6666-4666-8666-666666666666")
            .unwrap()
            .discs,
        [
            (2, "https://x/preferred.png".into()),
            (4, "https://x/four.png".into())
        ]
    );
    for disc in [
        "null",
        "0",
        "\"0\"",
        "\"two\"",
        "\"\"",
        "{}",
        "\"4294967296\"",
    ] {
        let response = json(&format!(
            r#"{{"mbid_id":"a1a1a1a1-1111-4111-8111-111111111111","albums":[{{"release_group_id":"f6f6f6f6-6666-4666-8666-666666666666","cdart":[{{"disc":{disc},"url":"https://x/disc.png"}}]}}]}}"#
        ));
        assert!(
            artist_response(&response, "a1a1a1a1-1111-4111-8111-111111111111").is_err(),
            "{disc}"
        );
    }
    let legacy = json(
        r#"{"mbid_id":"a1a1a1a1-1111-4111-8111-111111111111","albums":[{"release_group_id":"f6f6f6f6-6666-4666-8666-666666666666","cdart":[{"url":"https://x/disc.png"}]}]}"#,
    );
    assert!(artist_response(&legacy, "a1a1a1a1-1111-4111-8111-111111111111").is_ok());
    assert_eq!(
        album_artwork(&legacy, "f6f6f6f6-6666-4666-8666-666666666666")
            .unwrap()
            .discs
            .len(),
        1
    );
}

#[test]
fn album_artwork_keeps_one_cover_and_one_image_per_disc() {
    let response = json(
        r#"{"albums":[{
          "release_group_id":"wanted",
          "albumcover":[
            {"url":"https://x/cover-a.jpg","likes":"2"},
            {"url":"https://x/cover-b.jpg","likes":"7"}
          ],
          "cdart":[
            {"url":"https://x/disc-2-a.png","disc":"2","likes":"3"},
            {"url":"https://x/disc-1.png","disc":"1","likes":"1"},
            {"url":"https://x/disc-2-b.png","disc":"2","likes":"9"}
          ]
        }]}"#,
    );
    let artwork = album_artwork(&response, "wanted").expect("the album");
    assert_eq!(artwork.cover.as_deref(), Some("https://x/cover-b.jpg"));
    assert_eq!(
        artwork.discs,
        [
            (1, "https://x/disc-1.png".into()),
            (2, "https://x/disc-2-b.png".into())
        ]
    );
    assert!(album_artwork(&response, "another").is_none());
}

#[test]
fn repeated_album_pools_share_cover_ranking_and_preserve_every_disc() {
    let group = "abcdefab-cdef-4abc-8def-abcdefabcdef";
    let first = format!(
        r#"{{"release_group_id":"{group}","albumcover":[{{"url":"first-cover","likes":"1"}}],"cdart":[{{"url":"disc-one","disc":"1"}},{{"url":"first-disc-two","disc":"2"}}]}}"#
    );
    let upper = group.to_ascii_uppercase();
    let second = format!(
        r#"{{"release_group_id":"{upper}","albumcover":[{{"url":"winning-cover","likes":"10"}}],"cdart":[{{"url":"winning-disc-two","disc":"02","likes":"1"}},{{"url":"disc-four","disc":"4"}}]}}"#
    );
    for (a, b) in [(&first, &second), (&second, &first)] {
        let response = json(&format!(r#"{{"albums":[{a},{b}]}}"#));
        let artwork = album_artwork(&response, group).unwrap();
        assert_eq!(artwork.cover.as_deref(), Some("winning-cover"));
        assert_eq!(
            artwork.discs,
            [
                (1, "disc-one".to_owned()),
                (2, "winning-disc-two".to_owned()),
                (4, "disc-four".to_owned())
            ]
        );
    }
}

#[test]
fn v32_addresses_artist_and_label_by_their_musicbrainz_identifiers() {
    assert_eq!(
        lookup_url("artist-id", "key"),
        "https://webservice.fanart.tv/v3.2/music/artist-id?api_key=key"
    );
    assert_eq!(
        label_lookup_url("label-id", "key"),
        "https://webservice.fanart.tv/v3.2/music/labels/label-id?api_key=key"
    );
}

#[test]
fn an_unidentified_response_is_not_silently_read_as_no_artwork() {
    assert!(artist_response(&json(r#"{"mbid_id":"artist-id"}"#), "artist-id").is_ok());
    assert!(artist_response(&json(r#"{}"#), "artist-id").is_err());
    assert!(label_response(&json(r#"{"id":"label-id"}"#), "label-id").is_ok());
    assert!(label_response(&json(r#"{}"#), "label-id").is_err());
}

#[test]
fn a_label_logo_comes_only_from_the_musiclabel_field() {
    let response = json(
        r#"{"musiclabel":[
          {"url":"https://x/plain.png","likes":"2"},
          {"url":"https://x/best.png","likes":"9"}
        ],"hdmusiclogo":[{"url":"https://x/artist.png","likes":"99"}]}"#,
    );
    assert_eq!(
        label_logo_url(&response).as_deref(),
        Some("https://x/best.png")
    );
}
