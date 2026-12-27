use super::*;

#[test]
fn a_merged_exact_edition_returns_positions_for_the_requested_link() {
    let requested = "aaaaaaaa-1111-4111-8111-111111111111";
    let canonical = "bbbbbbbb-2222-4222-8222-222222222222";
    let mut edition = json!({"id":canonical,"title":"Edition","media":[
        {"position":1,"tracks":[{"position":1,"title":"Track"}]}
    ]});
    for id in [canonical, requested] {
        edition["id"] = json!(id);
        let response = aede_core::json::parse(&edition.to_string()).unwrap();
        let result = edition_response(&response, requested).unwrap();
        assert_eq!(
            result["source"],
            format!("https://musicbrainz.org/release/{requested}")
        );
        assert_eq!(result["items"][0]["fields"]["title"], json!(["Track"]));
    }
    for invalid in [Value::Null, json!("invalid"), json!(42)] {
        edition["id"] = invalid;
        let response = aede_core::json::parse(&edition.to_string()).unwrap();
        assert_eq!(
            edition_response(&response, requested).unwrap_err().code,
            "file_tags_musicbrainz_response"
        );
    }
}

#[test]
fn provider_proposals_must_fit_the_actual_tag_writer() {
    let edition = |title: &str, genres| {
        json!({"title":title,"genres":genres,"media":[
            {"position":1,"tracks":[{"position":1,"title":"Track"}]}
        ]})
    };
    let full = "é".repeat(8192);
    let valid = proposals(&edition(&full, vec![json!({"name":"Rock"}); 32])).unwrap();
    assert_eq!(valid[0]["fields"]["album"], json!([full]));

    for reply in [
        edition("A\0title", vec![]),
        edition(&"é".repeat(8193), vec![]),
        edition("Album", vec![json!({"name":"Rock"}); 33]),
    ] {
        let error = proposals(&reply).unwrap_err();
        assert_eq!(error.status, StatusCode::BAD_GATEWAY);
        assert_eq!(error.code, "file_tags_musicbrainz_response");
    }
}

#[test]
fn unreadable_edition_text_or_genres_cannot_become_tag_proposals() {
    let edition = json!({"title":"Edition", "date":"2001", "genres":[{"name":"Rock"}],
        "media":[{"position":1,"tracks":[{"position":1,"title":"Track",
            "recording":{"title":"Recording"}}]}]});
    for (pointer, malformed) in [
        ("/title", json!({"name":"Edition"})),
        ("/date", json!(2001)),
        ("/genres", json!({"name":"Rock"})),
        ("/genres/0/name", json!(false)),
        ("/media/0/tracks/0/title", json!(["Track"])),
    ] {
        let mut reply = edition.clone();
        *reply.pointer_mut(pointer).unwrap() = malformed;
        assert_eq!(
            proposals(&reply).unwrap_err().code,
            "file_tags_musicbrainz_response",
            "{pointer}"
        );
    }

    let mut reply = edition;
    reply["media"][0]["tracks"][0]["title"] = Value::Null;
    reply["genres"] = Value::Null;
    let rows = proposals(&reply).unwrap();
    assert_eq!(rows[0]["fields"]["title"], json!(["Recording"]));
    assert!(rows[0]["fields"].get("genre").is_none());
    reply["media"][0]["tracks"][0]["recording"]["title"] = json!(17);
    assert_eq!(
        proposals(&reply).unwrap_err().code,
        "file_tags_musicbrainz_response"
    );
}

#[test]
fn proposals_retain_disc_positions_and_do_not_invent_absent_fields() {
    let release = json!({"title":"Fixture edition","date":"2001","artist-credit":[{"name":"Fixture band"}],"media":[{"position":2,"tracks":[{"position":1,"title":"Song"}]}]});
    let rows = proposals(&release).unwrap();
    assert_eq!(rows[0]["fields"]["album"], json!(["Fixture edition"]));
    assert_eq!(rows[0]["fields"]["album_artist"], json!(["Fixture band"]));
    assert!(rows[0]["fields"].get("artist").is_none());
    assert_eq!(rows[0]["disc"], 2);
    assert!(rows[0]["fields"].get("disc").is_none());
    assert_eq!(rows[0]["fields"]["track"], json!(["1/1"]));
    assert!(rows[0]["fields"].get("genre").is_none());
}

#[test]
fn release_track_credits_take_priority_and_recording_credits_fill_missing_fields() {
    let recording =
        json!({"title":"Recording title","artist-credit":[{"name":"Recording artist"}]});
    let release = json!({"title":"Compilation","artist-credit":[{"name":"Various Artists"}],
        "media":[{"position":1,"tracks":[
            {"position":1,"recording":recording.clone()},
            {"position":2,"title":"Edition title","artist-credit":[{"name":"Credited on this edition"}],"recording":recording}
        ]}]
    });
    let rows = proposals(&release).unwrap();
    assert_eq!(rows[0]["fields"]["title"], json!(["Recording title"]));
    assert_eq!(rows[0]["fields"]["artist"], json!(["Recording artist"]));
    assert_eq!(rows[1]["fields"]["title"], json!(["Edition title"]));
    assert_eq!(
        rows[1]["fields"]["artist"],
        json!(["Credited on this edition"])
    );
    assert_eq!(
        rows[1]["fields"]["album_artist"],
        json!(["Various Artists"])
    );
    assert_eq!(rows[1]["fields"]["disc"], json!(["1/1"]));
    assert_eq!(rows[1]["fields"]["track"], json!(["2/2"]));
}

#[test]
fn a_partial_track_list_uses_only_a_supported_total() {
    let release = |medium| json!({"media":[medium]});
    let mut medium = json!({"position":1,"tracks":[{"position":5,"title":"Fifth track"}]});
    let rows = proposals(&release(medium.clone())).unwrap();
    assert_eq!(rows[0]["track"], 5);
    assert!(rows[0]["fields"].get("track").is_none());
    medium["track-count"] = json!(9);
    let rows = proposals(&release(medium.clone())).unwrap();
    assert_eq!(rows[0]["fields"]["track"], json!(["5/9"]));
    medium["track-count"] = json!(4);
    assert!(proposals(&release(medium)).is_err());
}

#[test]
fn ambiguous_positions_and_unreadable_proposal_ids_fail_the_edition_lookup() {
    for edition in [
        json!({"media":[{"position":1,"tracks":[{"position":1},{"position":1}]}]}),
        json!({"media":[{"position":1,"tracks":[{"position":0}]}]}),
        json!({"media":[{"position":1,"tracks":[{"position":65_536}]}]}),
        json!({"media":[{"position":1},{"position":1}]}),
        json!({"media":[{"position":1,"tracks":[{"position":1,"recording":{"id":"not-a-uuid"}}]}]}),
        json!({"media":[{"position":1,"tracks":[{"position":1,"id":false}]}]}),
    ] {
        let error = proposals(&edition).unwrap_err();
        assert_eq!(error.status, StatusCode::BAD_GATEWAY);
        assert_eq!(error.code, "file_tags_musicbrainz_response");
    }
}

#[test]
fn proposal_recording_ids_use_the_acoustic_candidates_comparison_key() {
    let id = "abcd0000-0000-4000-8000-000000000001";
    let release = json!({"media":[{"position":1,"tracks":[
        {"position":1,"recording":{"id":id.to_ascii_uppercase()}},
        {"position":2,"recording":{"id":id}}
    ]}]});
    let rows = proposals(&release).unwrap();
    assert_eq!(
        rows.len(),
        2,
        "one recording may occur at several exact positions"
    );
    assert_eq!(rows[0]["recording_id"], id);
    assert_eq!(rows[1]["recording_id"], id);
}

#[test]
fn one_release_track_uuid_cannot_name_positions_on_two_discs() {
    let id = "abcd0000-0000-4000-8000-000000000001";
    let recording = "abcd0000-0000-4000-8000-000000000002";
    let mut release = json!({"media":[
        {"position":1,"tracks":[{"position":1,"id":id,"recording":{"id":recording}}]},
        {"position":2,"tracks":[{"position":1,"id":id.to_ascii_uppercase(),"recording":{"id":recording}}]}
    ]});
    let error = proposals(&release).unwrap_err();
    assert_eq!(error.code, "file_tags_musicbrainz_response");
    release["media"][1]["tracks"][0]["id"] = json!("abcd0000-0000-4000-8000-000000000003");
    assert_eq!(proposals(&release).unwrap().len(), 2);
}

#[test]
fn unreadable_artist_credits_cannot_become_partial_tag_proposals() {
    let mut release = json!({"media":[{"position":1,"tracks":[{
        "position":1,
        "recording":{"artist-credit":[{"name":"Recording fallback"}]}
    }]}]});
    for malformed in [
        json!({"name":"Wrong shape"}),
        json!([{"name":"First","joinphrase":" & "},{"artist":{"id":"a missing name"}}]),
        json!([{"name":"First","joinphrase":false},{"name":"Second"}]),
    ] {
        release["media"][0]["tracks"][0]["artist-credit"] = malformed;
        let error = proposals(&release).unwrap_err();
        assert_eq!(error.code, "file_tags_musicbrainz_response");
    }

    release["media"][0]["tracks"][0]["artist-credit"] = json!(null);
    let rows = proposals(&release).unwrap();
    assert_eq!(rows[0]["fields"]["artist"], json!(["Recording fallback"]));
    release["media"][0]["tracks"][0]["artist-credit"] = json!([
        {"name":"First","joinphrase":" & "},{"artist":{"name":"Second"}}
    ]);
    let rows = proposals(&release).unwrap();
    assert_eq!(rows[0]["fields"]["artist"], json!(["First & Second"]));
}
