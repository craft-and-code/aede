use super::*;
use crate::args::Args;
use aede_core::model::{CreditAttribute, ScannedFile, build};
use aede_core::sources::{Confidence, CreditLink, WorkLink};
use aede_core::tags::RawTags;

fn expression(words: &[&str]) -> String {
    track_query(&Args::parse(words.iter().map(|w| w.to_string())))
}

#[test]
fn asking_for_a_track_by_an_artist_accepts_either_reading() {
    // A track "by Miles Davis" should be found on a Miles Davis album
    // whether or not he is credited on that particular piece. That is an
    // OR — the one thing a pile of options could never say, and the reason
    // this mapping is a decision rather than a transcription.
    assert_eq!(
        expression(&["track", "So What", "--artist", "Miles Davis"]),
        "(artist:\"Miles Davis\" OR albumartist:\"Miles Davis\")"
    );
}

#[test]
fn each_filter_becomes_one_term_and_a_name_keeps_its_spaces() {
    assert_eq!(
        expression(&["track", "x", "--album", "Kind of Blue"]),
        "album:\"Kind of Blue\""
    );
    assert_eq!(
        expression(&["track", "x", "--comment", "vinyl"]),
        "comment:vinyl"
    );
    assert_eq!(
        expression(&["track", "x"]),
        "",
        "no filter is no expression"
    );
    assert_eq!(
        expression(&["track", "x", "--album", "Legion", "--comment", "rip"]),
        "album:Legion comment:rip"
    );
}

#[test]
fn json_keeps_every_rich_credit_detail_and_its_scope() {
    let mut tags = RawTags::default();
    tags.insert("artist", "Band");
    tags.insert("albumartist", "Band");
    tags.insert("album", "Record");
    tags.insert("title", "Song");
    tags.insert("work", "A Sonata");
    tags.insert("movement name", "Allegro");
    tags.insert("movement no", "I");
    tags.insert("total movements", "IV");
    tags.insert("performer:guitar", "Local Player");
    let catalog = build(
        vec![ScannedFile {
            path: "/music/song.flac".into(),
            size: 1,
            mtime: 1,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }],
        vec!["/music".into()],
        1,
        &[],
    );
    let track = &catalog.tracks[0];
    let sourced = vec![SourcedCreditLink {
        recording_id: track.recording_id,
        applicable_recording_ids: vec![track.recording_id].into(),
        work: Some(WorkLink {
            mbid: "work-id".into(),
            title: "Song Work".into(),
            ..Default::default()
        }),
        credit: CreditLink {
            relation_id: Some("relation-id".into()),
            role_id: Some("role-id".into()),
            role: "composer".into(),
            direction: Some("backward".into()),
            artist_mbid: "artist-id".into(),
            artist_name: "Canonical Writer".into(),
            credited_as: Some("The Writer".into()),
            attributes: vec![CreditAttribute {
                id: Some("attribute-id".into()),
                name: "additional".into(),
                value: Some("yes".into()),
                credited_as: Some("additional lyrics".into()),
            }],
            began: Some("1970".into()),
            ended: Some("1971".into()),
            over: Some(true),
            order: Some(2),
        },
        source: "musicbrainz".into(),
        confidence: Confidence::Identified,
        review: None,
        trusted: true,
        excluded: false,
        fetched_at: 42,
    }];

    let json = as_json(&catalog, track, &sourced, &[], &[]);
    assert_eq!(json.field_str("work_tag").as_deref(), Some("A Sonata"));
    assert_eq!(json.field_str("movement_tag").as_deref(), Some("Allegro"));
    assert_eq!(json.field_str("movement_number").as_deref(), Some("I"));
    assert_eq!(json.field_str("movement_total").as_deref(), Some("IV"));
    assert_eq!(
        movement_tag(catalog.file(track.file_id).unwrap()).as_deref(),
        Some("I/IV · Allegro")
    );
    let local = json
        .get("credits")
        .and_then(Json::as_arr)
        .expect("local credits")
        .iter()
        .find(|credit| credit.field_str("role").as_deref() == Some("performer"))
        .expect("performer credit");
    let local_attribute = local
        .get("attributes")
        .and_then(Json::as_arr)
        .and_then(|attributes| attributes.first())
        .expect("instrument attribute");
    assert_eq!(local_attribute.field_str("name").as_deref(), Some("guitar"));
    assert_eq!(local.field_str("source").as_deref(), Some("tags"));

    let external = json
        .get("sourced_credits")
        .and_then(Json::as_arr)
        .and_then(|credits| credits.first())
        .expect("sourced credit");
    assert_eq!(external.field_str("scope").as_deref(), Some("work"));
    assert_eq!(external.field_str("work_mbid").as_deref(), Some("work-id"));
    assert_eq!(
        external.field_str("relation_id").as_deref(),
        Some("relation-id")
    );
    assert_eq!(
        external.field_str("credited_as").as_deref(),
        Some("The Writer")
    );
    assert_eq!(external.field_u32("order"), Some(2));
    assert_eq!(
        external.field_str("confidence").as_deref(),
        Some("identified")
    );
}

#[test]
fn track_json_exposes_the_complete_attributed_analysis() {
    let mut tags = RawTags::default();
    tags.insert("artist", "Band");
    tags.insert("album", "Record");
    tags.insert("title", "Song");
    let mut catalog = build(
        vec![ScannedFile {
            path: "/music/song.flac".into(),
            size: 100,
            mtime: 25,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }],
        vec!["/music".into()],
        25,
        &[],
    );
    let report = aede_core::json::parse(
        r#"{"integrated_lufs":-14.2,"loudness_range_lu":6.0,"discontinuities":{"clicks":{"count":18,"events":[{"start_secs":2.5,"channel":1,"duration_secs":0.000159}]}}}"#,
    )
    .expect("analysis data");
    catalog.analyses.push(aede_core::analysis::FileAnalysis {
        path: "/music/song.flac".into(),
        source: "flaccompagnon".into(),
        size_bytes: 100,
        modified_unix: 25,
        integrated_lufs: Some(-14.2),
        source_data: Some(report.clone()),
        ..Default::default()
    });

    let json = as_json(&catalog, &catalog.tracks[0], &[], &[], &[]);
    let analyses = json
        .get("analyses")
        .and_then(Json::as_arr)
        .expect("analyses");
    assert_eq!(analyses.len(), 1);
    assert_eq!(
        analyses[0].field_str("source").as_deref(),
        Some("flaccompagnon")
    );
    assert_eq!(analyses[0].get("source_data"), Some(&report));
    assert_eq!(
        analyses[0].get("stale").and_then(Json::as_bool),
        Some(false)
    );
    let page = analysis_table(&catalog.analyses[0]).render();
    assert!(
        page.contains("Integrated loudness") && page.contains("-14.20 LUFS"),
        "{page}"
    );
    assert!(
        page.contains("Loudness range") && page.contains("6.00 LU"),
        "{page}"
    );
    assert!(
        page.contains("Clicks") && page.contains("18 (first at 2.500 s)"),
        "{page}"
    );
    assert!(
        page.contains("Click 1") && page.contains("at 2.500 s, channel 1, duration 0.000159 s"),
        "{page}"
    );
}

#[test]
fn human_track_analysis_distinguishes_audio_md5_from_file_hashes() {
    let record = aede_core::analysis::FileAnalysis {
        md5_state: Some("NoSignature".into()),
        file_md5: Some("0123456789abcdef0123456789abcdef".into()),
        source_data: Some(
            aede_core::json::parse(r#"{"file_crc32":"89abcdef"}"#).expect("source hash data"),
        ),
        ..Default::default()
    };

    let page = analysis_table(&record).render();
    assert!(
        page.contains("FLAC audio MD5") && page.contains("NoSignature"),
        "{page}"
    );
    assert!(
        page.contains("File MD5") && page.contains("0123456789abcdef0123456789abcdef"),
        "{page}"
    );
    assert!(
        page.contains("File CRC32") && page.contains("89abcdef"),
        "{page}"
    );
}

#[test]
fn selected_sacd_track_json_does_not_claim_its_whole_image_analysis() {
    let mut catalog = Catalog {
        files: vec![aede_core::model::AudioFile {
            id: 0,
            path: "/music/album.iso".into(),
            ..Default::default()
        }],
        tracks: vec![Track {
            id: 0,
            file_id: 0,
            sacd: Some(aede_core::sacd::Selection {
                area: 0,
                track: 0,
                first_frame: 150,
                frames: 22200,
            }),
            ..Default::default()
        }],
        ..Default::default()
    };
    catalog.analyses.push(aede_core::analysis::FileAnalysis {
        path: "/music/album.iso".into(),
        source: "flaccompagnon".into(),
        ..Default::default()
    });
    let selected = as_json(&catalog, &catalog.tracks[0], &[], &[], &[]);
    assert!(
        selected
            .get("analyses")
            .unwrap()
            .as_arr()
            .unwrap()
            .is_empty()
    );
    catalog.tracks[0].sacd = None;
    let whole = as_json(&catalog, &catalog.tracks[0], &[], &[], &[]);
    assert_eq!(whole.get("analyses").unwrap().as_arr().unwrap().len(), 1);
}
