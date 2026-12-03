use super::*;
use serde_json::json;

#[test]
fn catalogue_filter_choices_reject_empty_values_and_invalid_years() {
    for values in [
        json!({"display":"grid","sort":"title","year":0}),
        json!({"display":"list","sort":"date","year":1994}),
        json!({"display":"cover-flow","query":""}),
        json!({"display":"cover_flow","genre":""}),
    ] {
        serde_json::from_value::<Command>(json!({"type":"filters","values":values}))
            .unwrap()
            .validate()
            .unwrap();
    }
    for values in [
        json!({"display":""}),
        json!({"sort":""}),
        json!({"display":"unknown"}),
        json!({"sort":"unknown"}),
        json!({"year":-1}),
        json!({"year":10000}),
    ] {
        let command =
            serde_json::from_value::<Command>(json!({"type":"filters","values":values})).unwrap();
        assert!(
            command.validate().is_err(),
            "Invalid filter admitted: {values}"
        );
    }
}

#[test]
fn television_replacement_is_only_supported_for_chromecast() {
    for value in [
        json!({"type":"television","operation":"start","protocol":"airplay"}),
        json!({"type":"television","operation":"start","protocol":"airplay","content":"audio"}),
        json!({"type":"television","operation":"start","protocol":"airplay","content":"video"}),
        json!({"type":"television","operation":"start","protocol":"chromecast","device":"fixture","recognized":true,"replace":true}),
    ] {
        serde_json::from_value::<Command>(value.clone())
            .unwrap()
            .validate()
            .unwrap_or_else(|error| panic!("{value}: {error}"));
    }
    for replace in [true, false] {
        let command = serde_json::from_value::<Command>(json!({
            "type":"television", "operation":"start", "protocol":"airplay", "replace":replace
        }))
        .unwrap();
        assert!(
            command.validate().is_err(),
            "AirPlay ignored replace={replace}"
        );
    }
}

#[test]
fn supported_application_commands_have_finite_exact_wire_contracts() {
    for value in [
        json!({"type":"capabilities"}),
        json!({"type":"navigate","route":"#/albums"}),
        json!({"type":"queue","operation":"append","reference":"release:example"}),
        json!({"type":"volume","value":0.3}),
        json!({"type":"radio","operation":"search","query":"Example","offset":50}),
        json!({"type":"podcast","operation":"episodes","feed":"https://example.org/feed","offset":20}),
        json!({"type":"annotation","reference":"release:example","loved":true}),
    ] {
        serde_json::from_value::<Command>(value)
            .unwrap()
            .validate()
            .unwrap();
    }
}

#[test]
fn unrelated_fields_invalid_ranges_and_ambiguous_operations_are_refused() {
    for value in [
        json!({"type":"http","path":"/private"}),
        json!({"type":"navigate","route":"https://example.org"}),
        json!({"type":"navigate","route":"#/albums","token":"secret"}),
        json!({"type":"volume","value":2}),
        json!({"type":"seek","position_ms":-1}),
        json!({"type":"queue","operation":"list","reference":"release:ignored"}),
        json!({"type":"queue","operation":"remove"}),
        json!({"type":"radio","operation":"pause","query":"ignored"}),
        json!({"type":"podcast","operation":"subscriptions","episode":"ignored"}),
        json!({"type":"mtv","operation":"pause","year":1995}),
        json!({"type":"annotation","reference":"release:example"}),
        json!({"type":"annotation","reference":"release:example","rating":4,"clear_rating":true}),
        json!({"type":"annotation","reference":"release:example","rating":0}),
    ] {
        let refused = serde_json::from_value::<Command>(value.clone())
            .map_or(true, |command| command.validate().is_err());
        assert!(refused, "{value}");
    }
}

#[test]
fn catalogue_search_returns_exact_refs_with_bounded_pages() {
    for kind in [
        "artists",
        "albums",
        "tracks",
        "collections",
        "works",
        "recordings",
        "release_groups",
    ] {
        serde_json::from_value::<Command>(
            json!({"type":"search","kind":kind,"query":"Example","offset":2,"limit":5}),
        )
        .unwrap()
        .validate()
        .unwrap();
    }
    for value in [
        json!({"type":"search","kind":"albums","query":" "}),
        json!({"type":"search","kind":"albums","query":"Example","limit":51}),
        json!({"type":"search","kind":"albums","query":"Example","offset":-1}),
        json!({"type":"search","kind":"radio","query":"Example"}),
        json!({"type":"search","kind":"albums","query":"x".repeat(513)}),
    ] {
        assert!(
            serde_json::from_value::<Command>(value)
                .map_or(true, |command| command.validate().is_err())
        );
    }
}

#[test]
fn file_tag_contract_is_draft_only_bounded_and_excludes_primary_credentials() {
    for command in [
        json!({"type":"file_tags","operation":"list","limit":1}),
        json!({"type":"file_tags","operation":"add","references":["track:fixture"]}),
        json!({"type":"file_tags","operation":"stage","edits":[{"reference":"track:fixture","field":"genre","values":["Rock","Metal"]}]}),
        json!({"type":"file_tags","operation":"discard","references":["track:fixture"]}),
    ] {
        serde_json::from_value::<Command>(command)
            .unwrap()
            .validate()
            .unwrap();
    }
    for command in [
        json!({"type":"file_tags","operation":"write"}),
        json!({"type":"file_tags","operation":"stage","approval_password":"secret"}),
        json!({"type":"file_tags","operation":"add","references":["file:/elsewhere"]}),
        json!({"type":"file_tags","operation":"stage","edits":[{"reference":"track:fixture","field":"title","values":["x".repeat(4097)]}]}),
    ] {
        assert!(serde_json::from_value::<Command>(command).map_or(true, |c| c.validate().is_err()));
    }
}

#[test]
fn video_tag_drafts_keep_their_own_reference_vocabulary() {
    for command in [
        json!({"type":"file_tags","operation":"add","references":["video:fixture"]}),
        json!({"type":"file_tags","operation":"discard","references":["video:fixture"]}),
        json!({"type":"file_tags","operation":"stage","edits":[{"reference":"video:fixture","field":"title","values":["Concert"]}]}),
    ] {
        serde_json::from_value::<Command>(command)
            .unwrap()
            .validate()
            .unwrap();
    }
    for reference in [
        "video:",
        "video:  ",
        "video:bad\nkey",
        "file:/elsewhere",
        "release:fixture",
    ] {
        let command = serde_json::from_value::<Command>(json!({
            "type":"file_tags", "operation":"add", "references":[reference]
        }))
        .unwrap();
        assert!(command.validate().is_err(), "{reference:?}");
    }
    for command in [
        json!({"type":"annotation","reference":"video:fixture","loved":true}),
        json!({"type":"queue","operation":"append","reference":"video:fixture"}),
    ] {
        assert!(
            serde_json::from_value::<Command>(command)
                .unwrap()
                .validate()
                .is_err()
        );
    }
}
