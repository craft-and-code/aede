//! Public regressions for M1 source decisions and portable rules.

#[path = "fetch_output_support/filesystem.rs"]
mod filesystem;
#[path = "fetch_output_support/mod.rs"]
mod support;

use aede_core::{json, sources, store, user};
use sources::{ReviewDecision, SourceReview, Sources};
use support::Library;

#[test]
fn completed_source_imports_refuse_scalar_loss_and_preserve_every_store() {
    for sqlite in [false, true] {
        let library = Library::new("relationship-admission", false);
        if sqlite {
            assert!(store::sqlite::migrate(&library.data).unwrap());
        }
        user::save(&user::UserData::default(), &user::user_path(&library.data)).unwrap();
        let document = |facts: &str| {
            json::parse(&format!(
                r#"{{"format_version":2,"records":[{{"entity":"artist:miles davis","source":"musicbrainz","source_id":"561d854a-6a28-4aa7-8c99-323e6ce46c2a","confidence":"identified","facts":{facts}}}]}}"#
            )).unwrap()
        };
        let original = document(
            r#"{"relationships_complete":true,"members":[{"mbid":"player-id","side":"player","name":"Player","began":"1968","ended":"1979","over":false}]}"#,
        );
        let mut held = sources::from_json(&original).unwrap();
        held.set_review(SourceReview {
            entity: held.records[0].entity(),
            source: sources::MUSICBRAINZ.into(),
            source_id: held.records[0].source_id.clone(),
            decision: ReviewDecision::Accepted,
            reviewed_at: 5,
        });
        sources::save(&held, &sources::sources_path(&library.data)).unwrap();
        drop(aede_core::store_lock::StoreLock::acquire(&library.data).unwrap());
        let before_data = filesystem::snapshot(&library.data);
        let before_music = filesystem::snapshot(&library.music);
        let input = library.directory.join("incoming.json");
        for facts in [
            r#"{"relationships_complete":true,"members":[{"mbid":"player-id","side":"player","began":"1968","ended":1979,"over":false}]}"#,
            r#"{"relationships_complete":true,"members":[{"mbid":"player-id","side":"player","over":"false"}]}"#,
            r#"{"relationships_complete":true,"members":[{"mbid":"player-id","side":"player","relation_id":7}]}"#,
        ] {
            let text = document(facts).to_string_pretty();
            std::fs::write(&input, &text).unwrap();
            let output = library.run(&["sources", "--import", input.to_str().unwrap()]);
            assert!(
                !output.status.success(),
                "unreadable relationship accepted: {facts}"
            );
            assert!(String::from_utf8_lossy(&output.stderr).contains("completed membership"));
            assert_eq!(std::fs::read_to_string(&input).unwrap(), text);
            assert_eq!(filesystem::snapshot(&library.data), before_data);
            assert_eq!(filesystem::snapshot(&library.music), before_music);
        }
        std::fs::write(&input, original.to_string_pretty()).unwrap();
        let output = library.run(&["sources", "--import", input.to_str().unwrap()]);
        assert!(output.status.success(), "{output:?}");
        assert_eq!(
            sources::load_all(&sources::sources_path(&library.data))
                .unwrap()
                .unwrap(),
            held
        );
        assert_eq!(filesystem::snapshot(&library.music), before_music);
    }
}

#[test]
fn a_malformed_selector_refuses_the_whole_source_import() {
    let library = Library::new("source_selector_admission", false);
    let path = sources::sources_path(&library.data);
    let prior = std::fs::read(&path).unwrap();
    let input = library.directory.join("import.json");
    for selector in ["{}", r#"{"entity":7}"#, r#"{"entity":"miles davis"}"#] {
        let document = format!(
            r#"{{"format_version":2,"records":[{{"entity":"artist:miles davis","source":"musicbrainz","confidence":"identified","facts":{{"area":"Wrong replacement"}}}},{selector}]}}"#
        );
        std::fs::write(&input, &document).unwrap();
        let output = library.run(&["sources", "--import", input.to_str().unwrap()]);
        assert!(!output.status.success(), "accepted {selector}: {output:?}");
        assert!(String::from_utf8_lossy(&output.stderr).contains("readable entity"));
        assert_eq!(std::fs::read(&path).unwrap(), prior);
        assert_eq!(std::fs::read_to_string(&input).unwrap(), document);
    }
}

#[test]
fn repeated_json_keys_refuse_source_and_rule_imports_without_changes() {
    let library = Library::new("duplicate_source_properties", false);
    drop(aede_core::store_lock::StoreLock::acquire(&library.data).unwrap());
    let before_data = filesystem::snapshot(&library.data);
    let before_music = filesystem::snapshot(&library.music);
    let input = library.directory.join("incoming.json");
    let source_document = r#"{"format_version":2,"records":[{
        "entity":"artist:miles davis","source":"manual","confidence":"identified",
        "facts":{"area":"Original","\u0061rea":"Replacement"}
    }]}"#;
    let rules = format!(
        r#"{{"format":"aede-rules","format_version":1,"user":{},"sources":{source_document}}}"#,
        user::to_json(&user::UserData::default()).to_string_compact()
    );
    for (command, document) in [("sources", source_document), ("rules", rules.as_str())] {
        std::fs::write(&input, document).unwrap();
        let output = library.run(&[command, "--import", input.to_str().unwrap()]);
        assert!(!output.status.success(), "{command} accepted repeated keys");
        assert!(String::from_utf8_lossy(&output.stderr).contains("duplicate object key"));
        assert_eq!(filesystem::snapshot(&library.data), before_data);
        assert_eq!(filesystem::snapshot(&library.music), before_music);
        assert_eq!(std::fs::read_to_string(&input).unwrap(), document);
    }

    let active = sources::sources_path(&library.data);
    std::fs::write(&active, source_document).unwrap();
    let output = library.run(&["sources", "--export"]);
    assert!(
        !output.status.success(),
        "an ambiguous stored document was exported"
    );
    assert!(String::from_utf8_lossy(&output.stderr).contains("duplicate object key"));
    assert_eq!(std::fs::read_to_string(active).unwrap(), source_document);
}

#[test]
fn country_diagnostics_distinguish_untrusted_identity_from_a_missing_area() {
    use sources::{Confidence, Facts};

    for (name, confidence, decision, area, placed) in [
        (
            "pending",
            Confidence::Matched(80),
            None,
            Some("France"),
            false,
        ),
        (
            "rejected",
            Confidence::Identified,
            Some(ReviewDecision::Rejected),
            Some("France"),
            false,
        ),
        (
            "accepted",
            Confidence::Matched(80),
            Some(ReviewDecision::Accepted),
            Some("France"),
            true,
        ),
        ("no-area", Confidence::Identified, None, None, false),
    ] {
        let library = Library::new(name, false);
        let path = sources::sources_path(&library.data);
        let mut held = sources::load_all(&path).unwrap().unwrap();
        let record = &mut held.records[0];
        record.confidence = confidence;
        if let Facts::Artist(facts) = &mut record.facts {
            facts.area = area.map(str::to_string);
        }
        if let Some(decision) = decision {
            let review = SourceReview {
                entity: record.entity(),
                source: record.source.clone(),
                source_id: record.source_id.clone(),
                decision,
                reviewed_at: 2,
            };
            held.set_review(review);
        }
        sources::save(&held, &path).unwrap();
        let before_data = filesystem::snapshot(&library.data);
        let before_music = filesystem::snapshot(&library.music);
        let listing = library.run(&["countries", "--all"]);
        assert!(listing.status.success(), "{listing:?}");
        let out = String::from_utf8_lossy(&listing.stdout);
        let selection = library.run(&["artists", "--country", "France"]);
        assert_eq!(selection.status.success(), placed, "{selection:?}");
        let error = String::from_utf8_lossy(&selection.stderr);
        let exported = library.run(&["countries", "--json", "--all"]);
        assert!(exported.status.success(), "{exported:?}");
        let rows = json::parse(&String::from_utf8_lossy(&exported.stdout)).unwrap();
        assert_eq!(rows.as_arr().unwrap().len(), usize::from(placed));
        if !placed && area.is_some() {
            for diagnostic in [out.as_ref(), error.as_ref()] {
                assert!(
                    diagnostic.contains("untrusted") && diagnostic.contains("aede review --all"),
                    "{name}: {diagnostic}"
                );
                assert!(
                    !diagnostic.contains("gave an area for none"),
                    "{diagnostic}"
                );
                assert!(!diagnostic.contains("no area on record"), "{diagnostic}");
            }
        } else if area.is_none() {
            assert!(out.contains("gave an area for none"), "{out}");
            assert!(error.contains("gave an area for none"), "{error}");
            assert!(!out.contains("untrusted"), "{out}");
        } else {
            assert!(out.contains("France"), "{out}");
            assert!(!out.contains("untrusted"), "{out}");
        }
        assert_eq!(filesystem::snapshot(&library.data), before_data);
        assert_eq!(filesystem::snapshot(&library.music), before_music);
    }
}

#[test]
fn country_diagnostics_keep_unasked_untrusted_and_blank_artists_separate() {
    use aede_core::model::{self, EntityKind, ScannedFile};
    use aede_core::tags::RawTags;
    use sources::{ArtistFacts, Confidence, Facts, SourceRecord};

    let library = Library::new("mixed-countries", false);
    let names = ["Placed", "Pending", "Without Area", "Unasked"];
    let catalog = model::build(
        names
            .iter()
            .map(|name| {
                let mut tags = RawTags::default();
                tags.insert("artist", *name);
                tags.insert("albumartist", *name);
                tags.insert("album", "Album");
                tags.insert("title", "Track");
                ScannedFile {
                    path: library
                        .music
                        .join(format!("{name}.flac"))
                        .to_string_lossy()
                        .into(),
                    size: 1,
                    mtime: 1,
                    tags,
                    folder_cover: None,
                    sidecar: None,
                    integrity: None,
                    fingerprint: None,
                }
            })
            .collect(),
        vec![library.music.to_string_lossy().into()],
        1,
        &[],
    );
    store::save(&catalog, &store::catalog_path(&library.data)).unwrap();
    let mut held = Sources::default();
    for artist in &catalog.artists {
        if artist.name == "Unasked" {
            continue;
        }
        held.set(SourceRecord {
            key: user::EntityRef::of(&catalog, EntityKind::Artist, artist.id)
                .unwrap()
                .key,
            source: sources::MUSICBRAINZ.into(),
            source_id: None,
            fetched_at: 1,
            confidence: if artist.name == "Pending" {
                Confidence::Matched(80)
            } else {
                Confidence::Identified
            },
            facts: Facts::Artist(ArtistFacts {
                area: match artist.name.as_str() {
                    "Placed" => Some("Spain".into()),
                    "Pending" => Some("France".into()),
                    _ => None,
                },
                ..Default::default()
            }),
        });
    }
    sources::save(&held, &sources::sources_path(&library.data)).unwrap();
    let before_data = filesystem::snapshot(&library.data);
    let before_music = filesystem::snapshot(&library.music);
    let output = library.run(&["countries", "--all"]);
    assert!(output.status.success(), "{output:?}");
    let out = String::from_utf8_lossy(&output.stdout);
    assert!(out.contains("1 artist not asked about yet"), "{out}");
    assert!(
        out.contains("1 artist asked about, with no area on record"),
        "{out}"
    );
    assert!(
        out.contains("1 artist with an untrusted MusicBrainz identity"),
        "{out}"
    );
    assert!(out.contains("aede review --all"), "{out}");
    let selection = library.run(&["artists", "--country", "France"]);
    assert!(!selection.status.success());
    let error = String::from_utf8_lossy(&selection.stderr);
    assert!(error.contains("no country matches"), "{error}");
    assert!(error.contains("aede review --all"), "{error}");
    let review = library.run(&["review", "--all"]);
    assert!(
        review.status.success(),
        "the advertised command works: {review:?}"
    );
    assert_eq!(filesystem::snapshot(&library.data), before_data);
    assert_eq!(filesystem::snapshot(&library.music), before_music);
}

#[test]
fn m1_exports_cannot_replace_the_active_sqlite_catalogue() {
    for operation in [
        ["sources", "--export"],
        ["sources", "--template"],
        ["rules", "--export"],
    ] {
        let library = Library::new("protected_sqlite_export", false);
        assert!(store::sqlite::migrate(&library.data).unwrap());
        let database = store::catalog_path(&library.data);
        assert!(store::sqlite::is_catalog(&database));
        let original = std::fs::read(&database).unwrap();
        let before_data = filesystem::snapshot(&library.data);
        let before_music = filesystem::snapshot(&library.music);
        let destination = format!("--output={}", database.display());
        let output = library.run(&[operation[0], operation[1], &destination]);
        assert!(
            !output.status.success(),
            "{operation:?} replaced the active catalogue: {}",
            String::from_utf8_lossy(&output.stdout)
        );
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("active Aède store"),
            "{operation:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(std::fs::read(&database).unwrap(), original);
        assert_eq!(filesystem::snapshot(&library.data), before_data);
        assert_eq!(filesystem::snapshot(&library.music), before_music);
        assert!(store::load(&database).unwrap().is_some());

        let reports = library.directory.join("reports");
        let ordinary = reports.join(store::sqlite::FILE);
        let report = library.run(&[
            "sources",
            "--export",
            &format!("--output={}", ordinary.display()),
        ]);
        assert!(report.status.success(), "{report:?}");
        let document = json::parse(&std::fs::read_to_string(&ordinary).unwrap()).unwrap();
        assert!(!sources::from_json(&document).unwrap().records.is_empty());
        assert_eq!(filesystem::snapshot(&library.data), before_data);
        assert_eq!(filesystem::snapshot(&library.music), before_music);
    }
}

#[test]
fn an_empty_source_export_advises_a_working_template_file_command() {
    let library = Library::new("export_template_hint", false);
    sources::save(&Sources::default(), &sources::sources_path(&library.data)).unwrap();
    let before_data = filesystem::snapshot(&library.data);
    let before_music = filesystem::snapshot(&library.music);
    let output = library.run(&["sources", "--export"]);
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    let hint = error
        .lines()
        .map(str::trim)
        .find_map(|line| {
            line.strip_prefix("aede ")?
                .split_once(" writes a document")
                .map(|(command, _)| command)
        })
        .expect("the error supplies a template command");
    let destination = library.directory.join("authored sources.json");
    let arguments: Vec<_> = hint
        .split_whitespace()
        .map(|argument| argument.replace("<file>", destination.to_str().unwrap()))
        .collect();
    let arguments: Vec<_> = arguments.iter().map(String::as_str).collect();
    let created = library.run(&arguments);
    assert!(
        created.status.success(),
        "advertised command {arguments:?} failed: {}",
        String::from_utf8_lossy(&created.stderr)
    );
    let document =
        std::fs::read_to_string(destination).expect("the advertised command writes its named file");
    let template = sources::from_json(&json::parse(&document).unwrap()).unwrap();
    assert!(!template.records.is_empty());
    assert_eq!(filesystem::snapshot(&library.data), before_data);
    assert_eq!(filesystem::snapshot(&library.music), before_music);
}

#[test]
fn a_source_export_keeps_discogs_evidence_awaiting_refresh() {
    let library = Library::new("export_retained_label_profile", false);
    let path = sources::sources_path(&library.data);
    let stored = json::parse(
        r#"{"format_version":2,"records":[{
        "entity":"label:columbia","source":"discogs","source_id":"42","confidence":"identified",
        "fetched_at":0,"facts":{"summary":{"text":"Retained profile",
            "url":"https://www.discogs.com/label/42","lang":"und","licence":"CC0"}}
    }]}"#,
    )
    .unwrap();
    let held = sources::from_json(&stored).unwrap();
    sources::save(&held, &path).unwrap();
    assert!(sources::load(&path).unwrap().unwrap().records.is_empty());
    let before = std::fs::read(&path).unwrap();
    let output = library.run(&["sources", "--export"]);
    assert!(output.status.success(), "{output:?}");
    let document = json::parse_unique_keys(&String::from_utf8(output.stdout).unwrap()).unwrap();
    assert_eq!(sources::from_json(&document).unwrap(), held);
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn a_source_template_uses_only_the_structural_catalogue() {
    for sqlite in [false, true] {
        let library = Library::new("source-template-without-conclusions", false);
        if sqlite {
            assert!(store::sqlite::migrate(&library.data).unwrap());
        }
        let conclusions = aede_core::conclusions::conclusions_path(&library.data);
        let invalid = b"{ unreadable audio conclusions";
        std::fs::write(&conclusions, invalid).unwrap();
        let output = library.run(&["sources", "--template", "--source=manual", "Miles Davis"]);
        assert!(output.status.success(), "{output:?}");
        let document = json::parse_unique_keys(&String::from_utf8(output.stdout).unwrap()).unwrap();
        let template = sources::from_json(&document).unwrap();
        assert_eq!(template.records.len(), 1);
        assert_eq!(
            template.records[0].entity().to_token(),
            "artist:miles davis"
        );
        assert_eq!(template.records[0].source, "manual");
        assert_eq!(std::fs::read(conclusions).unwrap(), invalid);
    }
}

#[test]
fn the_source_inventory_counts_profiles_awaiting_refresh_without_showing_their_facts() {
    let library = Library::new("retained-label-profile-inventory", false);
    let path = sources::sources_path(&library.data);
    let document = json::parse(
        r#"{"format_version":2,"records":[{
        "entity":"label:columbia","source":"discogs","source_id":"42","confidence":"identified",
        "fetched_at":0,"facts":{"discogs":"https://www.discogs.com/label/42",
        "summary":{"text":"Retained profile text",
            "url":"https://www.discogs.com/label/42","lang":"und","licence":"CC0"}}
    }]}"#,
    )
    .unwrap();
    sources::save(&sources::from_json(&document).unwrap(), &path).unwrap();
    let before = std::fs::read(&path).unwrap();

    let summary = library.run(&["sources"]);
    assert!(summary.status.success(), "{summary:?}");
    let summary = String::from_utf8_lossy(&summary.stdout);
    assert!(
        summary.contains("discogs") && !summary.contains("nothing has been fetched"),
        "{summary}"
    );
    let listing = library.run(&["sources", "--list", "--source=discogs"]);
    assert!(listing.status.success(), "{listing:?}");
    let listing = String::from_utf8_lossy(&listing.stdout);
    assert!(
        listing.contains("label columbia") && listing.contains("profile awaiting refresh"),
        "{listing}"
    );
    for stale_fact in [
        "Retained profile text",
        "www.discogs.com/label/42",
        "has a profile",
    ] {
        assert!(!listing.contains(stale_fact), "{listing}");
    }
    assert_eq!(std::fs::read(path).unwrap(), before);
}

#[test]
fn reading_m1_data_creates_no_writer_lock() {
    let library = Library::new("reads", false);
    let before = filesystem::snapshot(&library.data);
    for arguments in [
        vec!["sources"],
        vec!["sources", "--list"],
        vec!["sources", "--export"],
        vec!["sources", "--template"],
        vec!["review"],
        vec!["rules"],
        vec!["fingerprint", "--list"],
    ] {
        let output = library.run(&arguments);
        assert!(
            output.status.success(),
            "{arguments:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            filesystem::snapshot(&library.data) == before,
            "{arguments:?} must leave data files and locks untouched"
        );
    }
}

fn decisions_only(library: &Library) -> Sources {
    let mut held = sources::load_all(&sources::sources_path(&library.data))
        .unwrap()
        .unwrap();
    let record = held.records.pop().unwrap();
    held.set_review(SourceReview {
        entity: record.entity(),
        source: record.source,
        source_id: record.source_id,
        decision: ReviewDecision::Rejected,
        reviewed_at: 1,
    });
    held.exclude_credit(
        aede_core::graph::RelationRef {
            source: user::EntityRef::new(aede_core::model::EntityKind::Artist, "miles davis"),
            kind: "credit:performer".into(),
            target: user::EntityRef::new(
                aede_core::model::EntityKind::Recording,
                "73eac6f8-522a-4eab-8cf5-1e708f666e31",
            ),
            provenance: sources::MUSICBRAINZ.into(),
            source_id: None,
        },
        1,
    );
    sources::save(&held, &sources::sources_path(&library.data)).unwrap();
    held
}

#[test]
fn decisions_without_cached_records_can_be_exported_and_forgotten() {
    for selected in [false, true] {
        let library = Library::new("decisions", false);
        let held = decisions_only(&library);
        let output = library.run(&["sources", "--export"]);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let exported =
            sources::from_json(&json::parse(&String::from_utf8(output.stdout).unwrap()).unwrap())
                .unwrap();
        assert_eq!(exported.reviews, held.reviews);
        assert_eq!(exported.credit_exclusions, held.credit_exclusions);
        let arguments = if selected {
            vec!["sources", "--forget", "--source=musicbrainz", "--yes"]
        } else {
            vec!["sources", "--forget", "--yes"]
        };
        let output = library.run(&arguments);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains("decision"));
        let after = sources::load_all(&sources::sources_path(&library.data))
            .unwrap()
            .unwrap();
        assert!(
            after.records.is_empty()
                && after.reviews.is_empty()
                && after.credit_exclusions.is_empty()
        );
    }
}

#[test]
fn source_and_rule_imports_refuse_duplicate_exclusion_rows_before_merging() {
    let library = Library::new("duplicate-credit-exclusion", false);
    let held = decisions_only(&library);
    // Import takes the persistent writer lock before it validates either document.
    drop(aede_core::store_lock::StoreLock::acquire(&library.data).unwrap());
    let before_data = filesystem::snapshot(&library.data);
    let mut document = sources::to_json(&held);
    let first = document.get("credit_exclusions").unwrap().as_arr().unwrap()[0].clone();
    let mut second = first.clone();
    second.set("excluded_at", 99u64.into());
    document.set("credit_exclusions", json::Json::Arr(vec![first, second]));

    let mut rules = aede_core::portable_rules::to_json(&user::UserData::default(), &held);
    rules.set("sources", document.clone());
    for (command, input) in [("sources", document), ("rules", rules)] {
        let path = library.directory.join(format!("{command}.json"));
        std::fs::write(&path, input.to_string_pretty()).unwrap();
        let imported = library.run(&[command, &format!("--import={}", path.display())]);
        assert!(!imported.status.success(), "{imported:?}");
        assert!(
            String::from_utf8_lossy(&imported.stderr).contains("duplicate credit exclusions"),
            "{imported:?}"
        );
        assert_eq!(filesystem::snapshot(&library.data), before_data);
    }
}

#[test]
fn stored_review_decisions_are_visible_and_filterable_without_cached_records() {
    let library = Library::new("decision_listing", false);
    let decisions = decisions_only(&library);
    let path = sources::sources_path(&library.data);
    let input = library.directory.join("decisions.json");
    std::fs::rename(&path, &input).unwrap();
    std::fs::remove_file(store::catalog_path(&library.data)).unwrap();

    let argument = format!("--import={}", input.display());
    let imported = library.run(&["sources", &argument]);
    assert!(imported.status.success(), "{imported:?}");
    assert!(String::from_utf8_lossy(&imported.stdout).contains("2 decisions imported"));
    assert_eq!(sources::load_all(&path).unwrap().unwrap(), decisions);
    let data_before = filesystem::snapshot(&library.data);
    let audio_before = filesystem::snapshot(&library.music);

    let summary = library.run(&["sources"]);
    assert!(summary.status.success(), "{summary:?}");
    let summary = String::from_utf8_lossy(&summary.stdout);
    for label in ["musicbrainz", "Reviews", "Credit exclusions"] {
        assert!(summary.contains(label), "{summary}");
    }

    let listed = library.run(&["sources", "--list", "--source=musicbrainz"]);
    assert!(listed.status.success(), "{listed:?}");
    let listed = String::from_utf8_lossy(&listed.stdout);
    for detail in ["rejected", "Credit exclusions", "credit:performer"] {
        assert!(listed.contains(detail), "{listed}");
    }
    let other = library.run(&["sources", "--list", "--source=another-provider"]);
    assert!(other.status.success(), "{other:?}");
    let other = String::from_utf8_lossy(&other.stdout);
    assert!(other.contains("another-provider"), "{other}");
    assert!(!other.contains("rejected") && !other.contains("Credit exclusions"));
    assert_eq!(filesystem::snapshot(&library.data), data_before);
    assert_eq!(filesystem::snapshot(&library.music), audio_before);
}

#[test]
fn source_inspection_keeps_waiting_claims_readable_before_a_scan() {
    let library = Library::new("sources_without_catalogue", false);
    let catalogue = store::catalog_path(&library.data);
    let analyses = aede_core::conclusions::conclusions_path(&library.data);
    std::fs::write(&analyses, "damaged analysis document").unwrap();
    let original = filesystem::snapshot(&library.data);
    let listed = library.run(&["sources", "--list"]);
    assert!(listed.status.success(), "{listed:?}");
    assert!(String::from_utf8_lossy(&listed.stdout).contains("in the catalog"));
    assert_eq!(filesystem::snapshot(&library.data), original);

    std::fs::remove_file(catalogue).unwrap();
    let remaining = filesystem::snapshot(&library.data);
    for arguments in [vec!["sources"], vec!["sources", "--list"]] {
        let output = library.run(&arguments);
        assert!(output.status.success(), "{arguments:?}: {output:?}");
        let output = String::from_utf8_lossy(&output.stdout);
        assert!(output.contains("musicbrainz"), "{output}");
        assert!(output.to_ascii_lowercase().contains("waiting"), "{output}");
        assert!(!output.contains("in the catalog"), "{output}");
        assert_eq!(filesystem::snapshot(&library.data), remaining);
    }
}

#[test]
fn relation_and_work_navigation_do_not_open_the_audio_conclusions() {
    use sources::{Confidence, Facts, SourceRecord, TrackFacts, WorkLink};

    let work = "abcdefab-cdef-4abc-8def-abcdefabcdef";
    for sqlite in [false, true] {
        let library = Library::new("graph-without-audio-conclusions", false);
        if sqlite {
            let _lock = aede_core::store_lock::StoreLock::acquire(&library.data).unwrap();
            assert!(store::sqlite::migrate(&library.data).unwrap());
        }
        let catalog = store::load_catalog_only(&store::catalog_path(&library.data))
            .unwrap()
            .unwrap();
        let recording = catalog.recording(catalog.tracks[0].recording_id).unwrap();
        let path = sources::sources_path(&library.data);
        let mut held = sources::load(&path).unwrap().unwrap();
        held.set(SourceRecord {
            key: user::EntityRef::of(&catalog, aede_core::model::EntityKind::Track, 0)
                .unwrap()
                .key,
            source: sources::MUSICBRAINZ.into(),
            source_id: recording.mbid.clone(),
            fetched_at: 1,
            confidence: Confidence::Identified,
            facts: Facts::Track(TrackFacts {
                recording: recording.mbid.clone(),
                works: vec![WorkLink {
                    mbid: work.into(),
                    title: "Retained Composition".into(),
                    ..Default::default()
                }],
                ..Default::default()
            }),
        });
        sources::save(&held, &path).unwrap();
        let edge = aede_core::graph::edges(&catalog, &held)
            .into_iter()
            .find(|edge| edge.target_name == "Retained Composition")
            .unwrap()
            .reference
            .id();
        std::fs::write(
            aede_core::conclusions::conclusions_path(&library.data),
            b"unreadable audio conclusions",
        )
        .unwrap();
        let before = filesystem::snapshot(&library.data);
        for (arguments, expected) in [
            (vec!["relations", "--json", "--all"], edge.as_str()),
            (vec!["relation", edge.as_str()], "Retained Composition"),
            (vec!["work", work], "Retained Composition"),
        ] {
            let output = library.run(&arguments);
            assert!(
                output.status.success(),
                "sqlite={sqlite}: {arguments:?} {output:?}"
            );
            assert!(String::from_utf8_lossy(&output.stdout).contains(expected));
            assert_eq!(filesystem::snapshot(&library.data), before);
        }
    }
}

#[test]
fn conflicting_source_operations_and_unused_filters_are_refused() {
    let library = Library::new("options", false);
    let path = sources::sources_path(&library.data);
    let before = std::fs::read(&path).unwrap();
    let before_music = filesystem::snapshot(&library.music);
    for arguments in [
        vec!["sources", "--export", "--forget"],
        vec!["sources", "--list", "--forget"],
        vec!["sources", "--source=musicbrainz"],
        vec!["sources", "--export", "--source=musicbrainz"],
    ] {
        let output = library.run(&arguments);
        assert!(!output.status.success(), "accepted {arguments:?}");
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
    assert_eq!(filesystem::snapshot(&library.music), before_music);
}

#[test]
fn an_empty_review_still_checks_its_window_options() {
    let library = Library::new("review", false);
    for arguments in [
        vec!["review", "--limit=bad"],
        vec!["review", "--offset=bad"],
    ] {
        let output = library.run(&arguments);
        assert!(!output.status.success(), "accepted {arguments:?}");
    }
}

#[test]
fn a_symbolic_review_filter_does_not_open_an_unrelated_proposal() {
    let library = Library::new("symbolic_review_filter", false);
    let path = sources::sources_path(&library.data);
    let mut held = sources::load_all(&path).unwrap().unwrap();
    held.records[0].confidence = sources::Confidence::Matched(80);
    sources::save(&held, &path).unwrap();
    let output = library.run(&["review", "???"]);
    assert!(output.status.success());
    let displayed = String::from_utf8_lossy(&output.stdout);
    assert!(
        displayed.contains("Nothing needing review matches"),
        "{displayed}"
    );
    assert!(!displayed.contains("approximate match"), "{displayed}");
}

#[test]
fn m1_audit_blank_review_source_filters_cannot_hide_pending_claims() {
    let library = Library::new("review_source_filter", false);
    let path = sources::sources_path(&library.data);
    let mut held = sources::load_all(&path).unwrap().unwrap();
    held.records[0].confidence = sources::Confidence::Matched(80);
    let mut custom = held.records[0].clone();
    custom.source = "Custom Provider".into();
    held.set(custom);
    sources::save(&held, &path).unwrap();
    let before_data = filesystem::snapshot(&library.data);
    let before_music = filesystem::snapshot(&library.music);

    for source in [sources::MUSICBRAINZ, "Custom Provider"] {
        let output = library.run(&["review", &format!("--source={source}")]);
        assert!(output.status.success());
        let shown = String::from_utf8_lossy(&output.stdout);
        assert!(shown.contains(source), "source={source}: {shown}");
        assert!(!shown.contains("Nothing needs review"), "{shown}");
    }
    // Unknown nonblank provider names remain valid literal filters.
    let absent = library.run(&["review", "--source=custom provider"]);
    assert!(absent.status.success());
    assert!(String::from_utf8_lossy(&absent.stdout).contains("Nothing needs review"));

    for value in ["", " ", "\t"] {
        for (command, interactive) in [("review", false), ("review", true), ("relations", false)] {
            let filter = format!("--source={value}");
            let mut arguments = vec![command, &filter];
            if interactive {
                arguments.push("--interactive");
            }
            let output = library.run(&arguments);
            assert!(
                !output.status.success(),
                "command={command}, value={value:?}, interactive={interactive} succeeded: {}",
                String::from_utf8_lossy(&output.stdout)
            );
            assert!(
                String::from_utf8_lossy(&output.stderr).contains("--source"),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(filesystem::snapshot(&library.data), before_data);
            assert_eq!(filesystem::snapshot(&library.music), before_music);
        }
    }
}

#[test]
fn fingerprint_listing_escapes_controls_without_changing_the_catalog() {
    let library = Library::new("fingerprint", false);
    let path = store::catalog_path(&library.data);
    let mut catalog = store::load(&path).unwrap().unwrap();
    catalog.files[0].path.push_str("\u{1b}[2J\rhidden");
    catalog.files[0]
        .fingerprint
        .as_mut()
        .unwrap()
        .data
        .push_str("\u{1b}]0;title\u{7}");
    store::save(&catalog, &path).unwrap();
    let before = std::fs::read(&path).unwrap();
    let before_music = filesystem::snapshot(&library.music);
    let before_audio = std::fs::read(&library.audio).unwrap();
    let output = library.run(&["fingerprint", "--list"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !output.stdout.contains(&0x1b)
            && !output.stdout.contains(&b'\r')
            && !output.stdout.contains(&7)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("\\u{1b}"));
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert_eq!(filesystem::snapshot(&library.music), before_music);
    assert_eq!(std::fs::read(&library.audio).unwrap(), before_audio);
}

#[cfg(unix)]
#[test]
fn rules_import_checks_both_destinations_before_writing_either() {
    let library = Library::new("rules", false);
    let user_path = user::user_path(&library.data);
    let mut incoming = user::UserData::default();
    incoming.same_artist.push(user::SameArtist {
        owner: user::LOCAL_USER.into(),
        spelling: "miles dewey davis".into(),
        filed_as: "miles davis".into(),
        created_at: 1,
    });
    user::save(&incoming, &user_path).unwrap();
    let rule_path = library.directory.join("rules.json");
    let export = library.run(&[
        "rules",
        "--export",
        &format!("--output={}", rule_path.display()),
    ]);
    assert!(export.status.success());
    user::save(&user::UserData::default(), &user_path).unwrap();
    let before_user = std::fs::read(&user_path).unwrap();
    let source_path = sources::sources_path(&library.data);
    let real = library.directory.join("real-sources.json");
    std::fs::rename(&source_path, &real).unwrap();
    std::os::unix::fs::symlink(&real, &source_path).unwrap();
    let before_sources = std::fs::read(&real).unwrap();
    let output = library.run(&["rules", &format!("--import={}", rule_path.display())]);
    assert!(!output.status.success());
    assert_eq!(std::fs::read(&user_path).unwrap(), before_user);
    assert_eq!(std::fs::read(&real).unwrap(), before_sources);

    let fresh = library.directory.join("new-data");
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_aede"))
        .arg("rules")
        .arg(format!("--import={}", rule_path.display()))
        .arg(format!("--data={}", fresh.display()))
        .env("NO_COLOR", "1")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        user::load(&user::user_path(&fresh))
            .unwrap()
            .unwrap()
            .same_artist
            .len(),
        1
    );
}

#[test]
fn source_review_works_with_unreadable_audio_conclusions() {
    for sqlite in [false, true] {
        let library = Library::new("source-review-without-conclusions", false);
        if sqlite {
            assert!(store::sqlite::migrate(&library.data).unwrap());
        }
        let catalogue = store::load_catalog_only(&store::catalog_path(&library.data))
            .unwrap()
            .unwrap();
        let source_path = sources::sources_path(&library.data);
        let mut held = sources::load_all(&source_path).unwrap().unwrap();
        held.records[0].confidence = sources::Confidence::Matched(75);
        let item = held.review_items(&catalogue).pop().unwrap();
        sources::save(&held, &source_path).unwrap();
        let conclusions = aede_core::conclusions::conclusions_path(&library.data);
        let invalid = b"{ unreadable audio conclusions";
        std::fs::write(&conclusions, invalid).unwrap();

        let listed = library.run(&["review"]);
        assert!(listed.status.success(), "{listed:?}");
        assert!(String::from_utf8_lossy(&listed.stdout).contains(&item.id));
        let rejected = library.run(&["review", "--reject", &item.id]);
        assert!(rejected.status.success(), "{rejected:?}");
        let held = sources::load_all(&source_path).unwrap().unwrap();
        assert_eq!(held.reviews.len(), 1);
        assert_eq!(held.reviews[0].decision, ReviewDecision::Rejected);
        assert_eq!(std::fs::read(conclusions).unwrap(), invalid);
    }
}

#[test]
fn credit_commands_work_with_unreadable_audio_conclusions() {
    for sqlite in [false, true] {
        let library = Library::new("credits-without-conclusions", false);
        if sqlite {
            assert!(store::sqlite::migrate(&library.data).unwrap());
        }
        let catalog = store::load_catalog_only(&store::catalog_path(&library.data))
            .unwrap()
            .unwrap();
        let token = user::EntityRef::of(
            &catalog,
            aede_core::model::EntityKind::Recording,
            catalog.recordings[0].id,
        )
        .unwrap()
        .to_token();
        let conclusions = aede_core::conclusions::conclusions_path(&library.data);
        let invalid = b"{ unreadable audio conclusions";
        std::fs::write(&conclusions, invalid).unwrap();

        let listed = library.run(&["credits", "--json"]);
        assert!(listed.status.success(), "{listed:?}");
        let summary = json::parse(&String::from_utf8_lossy(&listed.stdout)).unwrap();
        assert_eq!(
            summary
                .get("recordings")
                .and_then(|row| row.get("total"))
                .and_then(json::Json::as_u64),
            Some(1)
        );
        let added = library.run(&[
            "credit",
            "--add",
            &token,
            "--artist=Example Player",
            "--role=producer",
        ]);
        assert!(added.status.success(), "{added:?}");
        let held = sources::load_all(&sources::sources_path(&library.data))
            .unwrap()
            .unwrap();
        assert!(held.credit_links(&catalog).iter().any(|link| {
            link.source == "manual" && link.credit.artist_name == "Example Player"
        }));
        assert_eq!(std::fs::read(conclusions).unwrap(), invalid);
    }
}

#[test]
fn stored_credit_exclusion_can_be_undone_after_its_source_disappears() {
    let library = Library::new("missing-excluded-credit", false);
    let catalog = store::load_catalog_only(&store::catalog_path(&library.data))
        .unwrap()
        .unwrap();
    let token = user::EntityRef::of(
        &catalog,
        aede_core::model::EntityKind::Recording,
        catalog.recordings[0].id,
    )
    .unwrap()
    .to_token();
    let path = sources::sources_path(&library.data);
    let mut held = sources::load_all(&path).unwrap().unwrap();
    for artist in ["First Player", "Second Player"] {
        let id =
            aede_core::credit_edit::add(&catalog, &mut held, &token, artist, "", "producer", None)
                .unwrap();
        aede_core::credit_edit::exclude(&catalog, &mut held, &id, true).unwrap();
    }
    let first = held.credit_exclusions[0].relation.id();
    let second = held.credit_exclusions[1].relation.id();
    let observations = held.records.clone();
    held.records.retain(|record| record.source != "manual");
    sources::save(&held, &path).unwrap();

    let listed = library.run(&["sources", "--list"]);
    assert!(listed.status.success(), "{listed:?}");
    assert!(String::from_utf8_lossy(&listed.stdout).contains(&first));
    assert!(
        !library
            .run(&["credit", "--undo", &first[..8]])
            .status
            .success()
    );
    assert!(
        !library
            .run(&["credit", "--exclude", &first])
            .status
            .success()
    );
    let undone = library.run(&["credit", "--undo", &first.to_ascii_uppercase()]);
    assert!(undone.status.success(), "{undone:?}");
    let mut held = sources::load_all(&path).unwrap().unwrap();
    assert_eq!(held.credit_exclusions.len(), 1);
    assert_eq!(held.credit_exclusions[0].relation.id(), second);
    held.records = observations;
    let links = held.credit_links(&catalog);
    assert!(
        links
            .iter()
            .any(|link| link.credit.artist_name == "First Player" && !link.excluded)
    );
    assert!(
        links
            .iter()
            .any(|link| link.credit.artist_name == "Second Player" && link.excluded)
    );
}

#[test]
fn rules_import_reports_manual_records_and_decisions_separately() {
    let library = Library::new("rules-import-counts", false);
    let source_path = sources::sources_path(&library.data);
    let mut incoming = sources::load_all(&source_path).unwrap().unwrap();
    let record = &incoming.records[0];
    incoming.reviews.push(SourceReview {
        entity: record.entity(),
        source: record.source.clone(),
        source_id: record.source_id.clone(),
        decision: ReviewDecision::Rejected,
        reviewed_at: 20,
    });
    incoming.records[0].source = "manual".into();
    let rules = aede_core::portable_rules::to_json(&user::UserData::default(), &incoming);
    let path = library.directory.join("rules.json");
    std::fs::write(&path, rules.to_string_pretty()).unwrap();

    let result = library.run(&["rules", "--import", path.to_str().unwrap()]);
    assert!(result.status.success(), "{result:?}");
    let stdout = String::from_utf8_lossy(&result.stdout);
    assert!(
        stdout.contains("1 manual source record imported"),
        "{stdout}"
    );
    assert!(stdout.contains("1 source decision imported"), "{stdout}");
    let saved = sources::load_all(&source_path).unwrap().unwrap();
    assert_eq!(saved.reviews, incoming.reviews);
    assert!(saved.records.contains(&incoming.records[0]));
}

#[test]
fn a_rules_bundle_cannot_import_nonportable_data() {
    let library = Library::new("rules-scope", false);
    let rule_path = library.directory.join("rules.json");
    let export = library.run(&[
        "rules",
        "--export",
        &format!("--output={}", rule_path.display()),
    ]);
    assert!(export.status.success());
    let source_path = sources::sources_path(&library.data);
    let before_sources = std::fs::read(&source_path).unwrap();
    let original = json::parse(&std::fs::read_to_string(&rule_path).unwrap()).unwrap();
    let mut unrelated = user::UserData::default();
    unrelated
        .entry(
            user::LOCAL_USER,
            &user::EntityRef::new(aede_core::model::EntityKind::Artist, "miles davis"),
            1,
        )
        .loved = true;
    for (table, value) in [
        (
            "sources",
            json::parse(&String::from_utf8(before_sources.clone()).unwrap()).unwrap(),
        ),
        ("user", user::to_json(&unrelated)),
    ] {
        let mut document = original.clone();
        document.set(table, value);
        std::fs::write(&rule_path, document.to_string_pretty()).unwrap();
        let output = library.run(&["rules", &format!("--import={}", rule_path.display())]);
        assert!(
            !output.status.success(),
            "{table} data outside personal rules was accepted"
        );
        assert!(!user::user_path(&library.data).exists());
        assert_eq!(std::fs::read(&source_path).unwrap(), before_sources);
    }
}

#[test]
fn source_paragraphs_and_interactive_review_show_imported_text_literally() {
    let library = Library::new("paragraphs", false);
    let path = sources::sources_path(&library.data);
    let mut held = sources::load_all(&path).unwrap().unwrap();
    let record = &mut held.records[0];
    record.source = "manual".into();
    record.confidence = sources::Confidence::Matched(80);
    if let sources::Facts::Artist(facts) = &mut record.facts {
        facts.kind = Some("test\u{1b}[2J\rhidden".into());
        facts.summary = Some(sources::Prose {
            text: "Imported test paragraph\u{1b}[2J\rhidden".into(),
            url: "https://example.org/imported\u{1b}]0;title\u{7}".into(),
            lang: "en".into(),
            licence: "test data".into(),
        });
    }
    sources::save(&held, &path).unwrap();
    let before = std::fs::read(&path).unwrap();
    for arguments in [
        vec!["artist", "Miles Davis"],
        vec!["review", "--interactive"],
    ] {
        let output = library.run(&arguments);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            !output.stdout.contains(&0x1b)
                && !output.stdout.contains(&b'\r')
                && !output.stdout.contains(&7),
            "unsafe {arguments:?}"
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains("\\u{1b}"));
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
}

#[test]
fn credit_notes_remain_visible_when_an_exact_source_artist_enters_local_tags() {
    use aede_core::model::{self, EntityKind, ScannedFile};
    use aede_core::sources::{Confidence, CreditLink, Facts, SourceRecord, TrackFacts};
    use aede_core::tags::RawTags;

    let library = Library::new("credit-note-identity", false);
    let fixture = include_bytes!("../../aede-core/tests/fixtures/track.flac");
    std::fs::write(&library.audio, fixture).unwrap();
    let extra = library.music.join("contributor").join("01.flac");
    std::fs::create_dir_all(extra.parent().unwrap()).unwrap();
    std::fs::write(&extra, fixture).unwrap();
    let build = |local: bool| {
        let files = [
            ("Local Player", "player-id", &library.audio),
            ("External Writer", "writer-id", &extra),
        ]
        .into_iter()
        .take(if local { 2 } else { 1 })
        .enumerate()
        .map(|(index, (artist, mbid, path))| {
            let mut tags = RawTags::default();
            for (key, value) in [
                ("artist", artist),
                ("albumartist", artist),
                ("musicbrainz_artistid", mbid),
                ("album", "An Album"),
            ] {
                tags.insert(key, value);
            }
            tags.insert("title", format!("Song {index}"));
            tags.insert("musicbrainz_recordingid", format!("recording-{index}"));
            ScannedFile {
                path: path.to_string_lossy().into_owned(),
                size: fixture.len() as u64,
                mtime: 1,
                tags,
                folder_cover: None,
                sidecar: None,
                integrity: None,
                fingerprint: None,
            }
        })
        .collect();
        model::build(
            files,
            vec![library.music.to_string_lossy().into_owned()],
            1,
            &[],
        )
    };
    let before = build(false);
    let after = build(true);
    let path = store::catalog_path(&library.data);
    store::save(&before, &path).unwrap();
    let held = Sources {
        records: vec![SourceRecord {
            key: library.audio.to_string_lossy().into_owned(),
            source: sources::MUSICBRAINZ.into(),
            source_id: Some("recording-0".into()),
            fetched_at: 1,
            confidence: Confidence::Identified,
            facts: Facts::Track(TrackFacts {
                credits: vec![CreditLink {
                    relation_id: Some("same-credit-row".into()),
                    role_id: None,
                    role: "composer".into(),
                    direction: None,
                    artist_mbid: "writer-id".into(),
                    artist_name: "External Writer".into(),
                    credited_as: None,
                    attributes: Vec::new(),
                    began: None,
                    ended: None,
                    over: None,
                    order: None,
                }],
                relationships_complete: true,
                ..Default::default()
            }),
        }],
        ..Default::default()
    };
    sources::save(&held, &sources::sources_path(&library.data)).unwrap();
    user::save(&user::UserData::default(), &user::user_path(&library.data)).unwrap();
    aede_core::conclusions::save(
        &Default::default(),
        &aede_core::conclusions::conclusions_path(&library.data),
    )
    .unwrap();
    let source_before = std::fs::read(sources::sources_path(&library.data)).unwrap();
    let audio_before = filesystem::snapshot(&library.music);
    let read = |arguments: &[&str]| {
        let before = filesystem::snapshot(&library.data);
        let output = library.run(arguments);
        assert!(output.status.success(), "{arguments:?}: {output:?}");
        assert_eq!(
            filesystem::snapshot(&library.data),
            before,
            "{arguments:?} changed a store"
        );
        String::from_utf8(output.stdout).unwrap()
    };
    let edge = aede_core::graph::edges(&before, &held)
        .into_iter()
        .find(|edge| edge.reference.kind == "credit:composer")
        .unwrap();
    assert_eq!(
        edge.reference.source,
        user::EntityRef::new(EntityKind::Artist, "mbid:writer-id")
    );
    let output = library.run(&[
        "relation",
        &edge.reference.id(),
        "--text=Retained musical context",
        "--tag=booklet",
    ]);
    assert!(output.status.success(), "{output:?}");
    let personal_before = std::fs::read(user::user_path(&library.data)).unwrap();
    let mut missing = Vec::new();
    for (stage, catalog) in [
        ("source only", &before),
        ("exact artist local", &after),
        ("source only again", &before),
    ] {
        store::save(catalog, &path).unwrap();
        let rows = json::parse(&read(&["relations", "--tag=booklet", "--json", "--all"])).unwrap();
        if rows.as_arr().unwrap().len() != 1 {
            missing.push(stage);
        } else {
            assert_eq!(
                rows.as_arr().unwrap()[0]
                    .get("annotation")
                    .unwrap()
                    .field_str("note")
                    .as_deref(),
                Some("Retained musical context")
            );
        }
        let edge = aede_core::graph::edges(catalog, &held)
            .into_iter()
            .find(|edge| edge.reference.kind == "credit:composer")
            .unwrap();
        let detail = read(&["relation", &edge.reference.id()]);
        if !detail.contains("Retained musical context") {
            missing.push(stage);
        }
        let personal = user::load(&user::user_path(&library.data))
            .unwrap()
            .unwrap();
        assert!(
            aede_core::doctor::orphaned_relation_annotations(catalog, &held, &personal).is_empty(),
            "the same live credit is not an orphan: {stage}"
        );
        let report = library.directory.join("graph.json");
        read(&["export", "--graph", "--output", report.to_str().unwrap()]);
        let graph = json::parse(&std::fs::read_to_string(&report).unwrap()).unwrap();
        let credit = graph
            .get("relations")
            .unwrap()
            .as_arr()
            .unwrap()
            .iter()
            .find(|row| row.field_str("relation").as_deref() == Some("credit:composer"))
            .unwrap();
        if credit
            .get("annotation")
            .unwrap()
            .field_str("note")
            .as_deref()
            != Some("Retained musical context")
        {
            missing.push(stage);
        }
        assert_eq!(
            std::fs::read(user::user_path(&library.data)).unwrap(),
            personal_before
        );
        assert_eq!(
            std::fs::read(sources::sources_path(&library.data)).unwrap(),
            source_before
        );
    }
    assert_eq!(filesystem::snapshot(&library.music), audio_before);
    assert!(
        missing.is_empty(),
        "the unchanged credit lost its personal context: {missing:?}"
    );
    store::save(&after, &path).unwrap();
    let local_edge = aede_core::graph::edges(&after, &held)
        .into_iter()
        .find(|edge| edge.reference.kind == "credit:composer")
        .unwrap();
    let output = library.run(&[
        "relation",
        &local_edge.reference.id(),
        "--text=Edited through local identity",
    ]);
    assert!(output.status.success(), "{output:?}");
    let personal = user::load(&user::user_path(&library.data))
        .unwrap()
        .unwrap();
    assert_eq!(personal.relation_annotations.len(), 1);
    assert_eq!(personal.relation_annotations[0].relation, edge.reference);
    assert_eq!(
        personal.relation_annotations[0].note.as_deref(),
        Some("Edited through local identity")
    );
    let output = library.run(&[
        "relation",
        &local_edge.reference.id(),
        "--tag=booklet",
        "--remove",
    ]);
    assert!(output.status.success(), "{output:?}");
    let personal = user::load(&user::user_path(&library.data))
        .unwrap()
        .unwrap();
    assert_eq!(personal.relation_annotations.len(), 1);
    assert!(personal.relation_annotations[0].tags.is_empty());
    assert_eq!(
        personal.relation_annotations[0].note.as_deref(),
        Some("Edited through local identity")
    );
    let output = library.run(&["relation", &local_edge.reference.id(), "--remove"]);
    assert!(output.status.success(), "{output:?}");
    assert!(
        user::load(&user::user_path(&library.data))
            .unwrap()
            .unwrap()
            .relation_annotations
            .is_empty()
    );
    let output = library.run(&[
        "relation",
        &local_edge.reference.id(),
        "--text=New local credit context",
    ]);
    assert!(output.status.success(), "{output:?}");
    let personal = user::load(&user::user_path(&library.data))
        .unwrap()
        .unwrap();
    assert_eq!(
        personal.relation_annotations[0].relation.source,
        edge.reference.source
    );
    store::save(&before, &path).unwrap();
    assert!(read(&["relation", &edge.reference.id()]).contains("New local credit context"));
    assert_eq!(filesystem::snapshot(&library.music), audio_before);
    assert_eq!(
        std::fs::read(sources::sources_path(&library.data)).unwrap(),
        source_before
    );
}

#[test]
fn track_parent_navigation_keeps_the_trusted_snapshot_and_independent_evidence() {
    use aede_core::model::{self, CreditAttribute, ScannedFile};
    use aede_core::sources::{
        Confidence, Facts, SourceRecord, TrackFacts, WorkLink, WorkParentLink,
    };
    use aede_core::tags::RawTags;

    const RECORDING: &str = "73eac6f8-522a-4eab-8cf5-1e708f666e31";
    for scenario in [
        "pending-first",
        "pending-reversed",
        "rejected-first",
        "accepted-older-lookup",
        "latest-trusted-first",
        "latest-trusted-reversed",
        "both-pending",
        "both-rejected",
        "different-sources",
        "different-parents",
    ] {
        let library = Library::new("parent-snapshots", false);
        let previous = store::load(&store::catalog_path(&library.data))
            .unwrap()
            .unwrap();
        let second_audio = library.music.join("02.flac");
        std::fs::write(&second_audio, b"another unchanged audio sentinel").unwrap();
        let files = [&library.audio, &second_audio]
            .into_iter()
            .enumerate()
            .map(|(index, audio)| {
                let mut tags = RawTags {
                    fields: previous.files[0].tags.clone(),
                    ..Default::default()
                };
                tags.fields.remove("title");
                tags.insert(
                    "title",
                    if index == 0 {
                        "So What"
                    } else {
                        "Another Placement"
                    },
                );
                ScannedFile {
                    path: audio.to_string_lossy().into_owned(),
                    size: 24,
                    mtime: 1,
                    tags,
                    folder_cover: None,
                    sidecar: None,
                    integrity: None,
                    fingerprint: None,
                }
            })
            .collect();
        let catalog = model::build(files, previous.roots, 1, &[]);
        assert_eq!(catalog.recordings.len(), 1);
        store::save(&catalog, &store::catalog_path(&library.data)).unwrap();
        let mut records: Vec<_> = [&library.audio, &second_audio]
            .into_iter()
            .enumerate()
            .map(|(index, audio)| SourceRecord {
                key: audio.to_string_lossy().into_owned(),
                source: sources::MUSICBRAINZ.into(),
                source_id: Some(RECORDING.into()),
                confidence: if index == 0 {
                    Confidence::matched(75)
                } else {
                    Confidence::Identified
                },
                fetched_at: if index == 0 { 20 } else { 10 },
                facts: Facts::Track(TrackFacts {
                    recording: Some(RECORDING.into()),
                    works: vec![WorkLink {
                        mbid: "child-work".into(),
                        title: "Child Work".into(),
                        parents: vec![WorkParentLink {
                            mbid: "parent-work".into(),
                            title: if index == 0 {
                                "Old Parent"
                            } else {
                                "New Parent"
                            }
                            .into(),
                            relation_id: Some("same-parent-relationship".into()),
                            attributes: vec![CreditAttribute {
                                id: None,
                                name: if index == 0 { "movement" } else { "act" }.into(),
                                value: None,
                                credited_as: None,
                            }],
                            order: Some(index as u32 + 1),
                            ..Default::default()
                        }],
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
            })
            .collect();
        let mut decisions = [None, None];
        match scenario {
            "rejected-first" => {
                records[0].confidence = Confidence::Identified;
                decisions[0] = Some(ReviewDecision::Rejected);
            }
            "accepted-older-lookup" => decisions[0] = Some(ReviewDecision::Accepted),
            "latest-trusted-first" | "latest-trusted-reversed" => {
                records[0].confidence = Confidence::Identified;
                records[0].fetched_at = 10;
                records[1].fetched_at = 20;
            }
            "both-pending" => records[1].confidence = Confidence::matched(80),
            "both-rejected" => decisions = [Some(ReviewDecision::Rejected); 2],
            "different-sources" => records[1].source = "second-opinion".into(),
            "different-parents" => {
                let Facts::Track(facts) = &mut records[1].facts else {
                    unreachable!();
                };
                facts.works[0].parents[0].mbid = "another-parent".into();
            }
            _ => {}
        }
        let mut held = Sources::default();
        for (record, decision) in records.iter().zip(decisions) {
            if let Some(decision) = decision {
                held.set_review(SourceReview {
                    entity: record.entity(),
                    source: record.source.clone(),
                    source_id: record.source_id.clone(),
                    decision,
                    reviewed_at: 30,
                });
            }
        }
        if scenario.ends_with("reversed") {
            records.reverse();
        }
        held.records = records;
        sources::save(&held, &sources::sources_path(&library.data)).unwrap();
        user::save(&user::UserData::default(), &user::user_path(&library.data)).unwrap();
        aede_core::conclusions::save(
            &Default::default(),
            &aede_core::conclusions::conclusions_path(&library.data),
        )
        .unwrap();
        let stores_before = filesystem::snapshot(&library.data);
        let audio_before = filesystem::snapshot(&library.music);
        let read = |arguments: &[&str]| {
            let output = library.run(arguments);
            assert!(
                output.status.success(),
                "{scenario}: {arguments:?}: {output:?}"
            );
            assert_eq!(
                filesystem::snapshot(&library.data),
                stores_before,
                "{scenario}: {arguments:?}"
            );
            assert_eq!(
                filesystem::snapshot(&library.music),
                audio_before,
                "{scenario}: {arguments:?}"
            );
            String::from_utf8(output.stdout).unwrap()
        };
        let page = read(&["track", "So What"]);
        let trusted = !matches!(scenario, "both-pending" | "both-rejected");
        let parent = if scenario == "different-parents" {
            "another-parent"
        } else {
            "parent-work"
        };
        assert_eq!(
            page.contains(&format!("aede work '{parent}'")),
            trusted,
            "{scenario} lost the parent relationship's navigation: {page}"
        );
        let separate = matches!(scenario, "different-sources" | "different-parents");
        let expected_title = if matches!(
            scenario,
            "accepted-older-lookup" | "both-pending" | "both-rejected"
        ) {
            "Old Parent"
        } else {
            "New Parent"
        };
        assert!(page.contains(expected_title), "{scenario}: {page}");
        if !separate {
            let hidden_title = if expected_title == "Old Parent" {
                "New Parent"
            } else {
                "Old Parent"
            };
            assert!(!page.contains(hidden_title), "{scenario}: {page}");
        } else {
            assert!(
                page.contains("Old Parent") && page.contains("New Parent"),
                "{scenario}: {page}"
            );
        }
        let track = json::parse(&read(&["track", "So What", "--json"])).unwrap();
        assert_eq!(
            track.as_arr().unwrap()[0]
                .get("parent_works")
                .unwrap()
                .as_arr()
                .unwrap()
                .len(),
            2
        );
        let query =
            json::parse(&read(&["query", &format!("work.mbid:={parent}"), "--json"])).unwrap();
        assert_eq!(
            query.as_arr().unwrap().len(),
            if trusted { 2 } else { 0 },
            "{scenario}"
        );
        let exported = json::parse(&read(&["export", "--graph"])).unwrap();
        assert_eq!(
            sources::from_json(exported.get("sources").unwrap()).unwrap(),
            held
        );
        let parents: Vec<_> = exported
            .get("relations")
            .unwrap()
            .as_arr()
            .unwrap()
            .iter()
            .filter(|row| row.field_str("relation").as_deref() == Some("part_of_work"))
            .collect();
        assert_eq!(parents.len(), if separate { 2 } else { 1 });
        if !separate {
            assert_eq!(
                parents[0].field_str("target_name").as_deref(),
                Some(expected_title)
            );
            assert_eq!(
                parents[0].get("trusted").and_then(json::Json::as_bool),
                Some(trusted)
            );
            assert_eq!(parents[0].field_u64("weight"), Some(2));
        }
    }
}

#[cfg(unix)]
#[test]
fn m0_audit_sources_and_rules_import_refuse_special_files_without_holding_the_writer() {
    use aede_core::{portable_rules, store_lock::StoreLock};
    use std::os::unix::fs::{FileTypeExt, symlink};
    use std::path::Path;
    use std::process::{Child, Command, Output, Stdio};
    use std::time::{Duration, Instant};

    // An old reader blocks on the FIFO. Always reap our own child, including
    // on an assertion/setup failure, before Library removes its directory.
    struct ImportChild(Option<Child>);
    impl Drop for ImportChild {
        fn drop(&mut self) {
            if let Some(mut child) = self.0.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }
    fn import(library: &Library, command: &str, input: &Path) -> (bool, Output) {
        let mut child = ImportChild(Some(
            Command::new(env!("CARGO_BIN_EXE_aede"))
                .arg(command)
                .arg(format!("--import={}", input.display()))
                .arg(format!("--data={}", library.data.display()))
                .env("NO_COLOR", "1")
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap(),
        ));
        let deadline = Instant::now() + Duration::from_secs(3);
        let timed_out = loop {
            if child.0.as_mut().unwrap().try_wait().unwrap().is_some() {
                break false;
            }
            if Instant::now() >= deadline {
                child.0.as_mut().unwrap().kill().unwrap();
                break true;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        let output = child.0.take().unwrap().wait_with_output().unwrap();
        (timed_out, output)
    }
    fn other_stores(library: &Library) -> Vec<(std::path::PathBuf, Vec<u8>)> {
        filesystem::snapshot(&library.data)
            .into_iter()
            .filter(|(path, _)| {
                path != Path::new(user::USER_FILE) && path != Path::new(sources::SOURCES_FILE)
            })
            .collect()
    }

    let mut failures = Vec::new();
    for command in ["sources", "rules"] {
        let library = Library::new(&format!("import-regular-{command}"), false);
        let user_path = user::user_path(&library.data);
        let mut held_user = user::UserData::default();
        held_user.same_artist.push(user::SameArtist {
            owner: user::LOCAL_USER.into(),
            spelling: "retained unrelated spelling".into(),
            filed_as: "retained unrelated artist".into(),
            created_at: 1,
        });
        user::save(&held_user, &user_path).unwrap();
        // The lock file is persistent; create it before the byte snapshot.
        drop(StoreLock::try_acquire(&library.data).unwrap());
        let data_before = filesystem::snapshot(&library.data);
        let music_before = filesystem::snapshot(&library.music);
        let fifo = library.directory.join("input.fifo");
        assert!(
            Command::new("mkfifo")
                .arg(&fifo)
                .status()
                .unwrap()
                .success()
        );
        let directory = library.directory.join("input-directory");
        std::fs::create_dir(&directory).unwrap();
        let missing = library.directory.join("missing.json");
        for (kind, input) in [
            ("fifo", fifo.as_path()),
            ("directory", directory.as_path()),
            ("device", Path::new("/dev/null")),
            ("missing", missing.as_path()),
        ] {
            let (timed_out, output) = import(&library, command, input);
            let released = StoreLock::try_acquire(&library.data).is_ok();
            if timed_out || output.status.success() || !released {
                failures.push(format!(
                    "{command}/{kind}: timed_out={timed_out}, status={}, writer_released={released}, stderr={}",
                    output.status,
                    String::from_utf8_lossy(&output.stderr)
                ));
            }
            if filesystem::snapshot(&library.data) != data_before
                || filesystem::snapshot(&library.music) != music_before
            {
                failures.push(format!(
                    "{command}/{kind}: a refused import changed a store or audio"
                ));
            }
        }
        assert!(
            std::fs::symlink_metadata(&fifo)
                .unwrap()
                .file_type()
                .is_fifo()
        );
        assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 0);
        assert!(
            std::fs::metadata("/dev/null")
                .unwrap()
                .file_type()
                .is_char_device()
        );
        assert!(!missing.exists());

        let incoming = decisions_only(&library);
        let mut expected = sources::load_all(&sources::sources_path(&library.data))
            .unwrap()
            .unwrap();
        portable_rules::merge_sources(&mut expected, incoming.clone());
        let mut incoming_user = user::UserData::default();
        incoming_user.same_artist.push(user::SameArtist {
            owner: user::LOCAL_USER.into(),
            spelling: "imported spelling".into(),
            filed_as: "imported artist".into(),
            created_at: 2,
        });
        let document = if command == "sources" {
            sources::to_json(&incoming)
        } else {
            portable_rules::to_json(&incoming_user, &incoming)
        };
        let input = library.directory.join("input.json");
        let input_bytes = document.to_string_pretty().into_bytes();
        std::fs::write(&input, &input_bytes).unwrap();
        let linked = library.directory.join("input-link.json");
        symlink(&input, &linked).unwrap();
        let unrelated_before = other_stores(&library);
        for (kind, input) in [("regular", &input), ("link", &linked)] {
            let (timed_out, output) = import(&library, command, input);
            let released = StoreLock::try_acquire(&library.data).is_ok();
            let actual = sources::load_all(&sources::sources_path(&library.data))
                .unwrap()
                .unwrap();
            let personal = user::load(&user_path).unwrap().unwrap();
            if timed_out
                || !output.status.success()
                || !released
                || sources::to_json(&actual) != sources::to_json(&expected)
                || personal.same_artist.len() != if command == "rules" { 2 } else { 1 }
                || !personal
                    .same_artist
                    .iter()
                    .any(|rule| rule.spelling == "retained unrelated spelling")
                || other_stores(&library) != unrelated_before
                || filesystem::snapshot(&library.music) != music_before
                || std::fs::read(input).unwrap() != input_bytes
            {
                failures.push(format!(
                    "{command}/{kind}: valid import failed or lost retained/input data; status={}, stderr={}",
                    output.status, String::from_utf8_lossy(&output.stderr)
                ));
            }
        }
        assert!(
            std::fs::symlink_metadata(&linked)
                .unwrap()
                .file_type()
                .is_symlink()
        );
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn fingerprint_positionals_filter_list_and_preview_by_name_inside_the_path_scope() {
    let library = Library::new("jazz-fingerprints", false);
    let path = store::catalog_path(&library.data);
    let mut catalog = store::load(&path).unwrap().unwrap();
    catalog.files[0].tags.insert(
        "artists".into(),
        vec!["First Person".into(), "Second Person".into()],
    );
    store::save(&catalog, &path).unwrap();
    let before = filesystem::snapshot(&library.data);
    let folder = library.music.to_str().unwrap();
    let file = library.audio.to_str().unwrap();
    for args in [
        &["fingerprint", "--list", "Miles Davis"][..],
        &["fingerprint", "--list", "Second Person", folder],
        &["fingerprint", "--list", file, "No Such Track", "So What"],
        &[
            "fingerprint",
            "--dry-run",
            "--full",
            folder,
            "Second Person",
        ],
    ] {
        let result = library.run(args);
        assert!(result.status.success(), "{args:?} {result:?}");
        assert!(
            String::from_utf8_lossy(&result.stdout).contains(file),
            "{args:?}"
        );
    }
    let absent = library.run(&["fingerprint", "--list", folder, "No Such Track"]);
    assert!(absent.status.success());
    assert!(String::from_utf8_lossy(&absent.stdout).contains("no file here"));
    assert_eq!(filesystem::snapshot(&library.data), before);
}

#[test]
fn fingerprint_never_treats_an_explicit_missing_path_or_blank_argument_as_a_name() {
    let library = Library::new("jazz-fingerprints", false);
    let missing = library.music.join("missing");
    for raw in [
        "   ",
        "missing-track.flac",
        "./missing",
        missing.to_str().unwrap(),
    ] {
        let output = library.run(&["fingerprint", "--list", "Miles Davis", raw]);
        assert!(!output.status.success(), "{raw}: {output:?}");
        assert!(output.stdout.is_empty());
    }
}
