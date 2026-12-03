#![cfg(feature = "fetch")]

use aede_core::sources::{self, ArtistFacts, Confidence, Facts, SourceRecord, Sources};
use std::process::Command;

#[test]
fn m1_audit_empty_locale_overrides_do_not_hide_the_terminal_language() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "aede_summary_locale_{}_{nonce}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let held = Sources {
        records: vec![SourceRecord {
            key: "locale fixture".into(),
            source: sources::MUSICBRAINZ.into(),
            source_id: Some("11111111-1111-4111-8111-111111111111".into()),
            fetched_at: 1,
            confidence: Confidence::Identified,
            facts: Facts::Artist(ArtistFacts {
                wikidata: Some("https://www.wikidata.org/wiki/Q11649".into()),
                ..Default::default()
            }),
        }],
        ..Default::default()
    };
    let source_path = sources::sources_path(&root);
    sources::save(&held, &source_path).unwrap();
    let bytes = std::fs::read(&source_path).unwrap();
    for (all, lang, explicit, expected) in [
        (Some(""), "fr_FR.UTF-8", None, "fr, en"),
        (None, "fr_FR.UTF-8", None, "fr, en"),
        (Some("de_DE.UTF-8"), "fr_FR.UTF-8", None, "de, en"),
        (Some(""), "fr_FR.UTF-8", Some("es"), "es, en"),
        (Some("de_DE.UTF-8"), "fr_FR.UTF-8", Some("es"), "es, en"),
        (Some("C"), "fr_FR.UTF-8", None, "en"),
        (Some(""), "", None, "en"),
    ] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_aede"));
        command
            .args(["fetch", "--summaries", "--dry-run", "--no-color"])
            .arg("--data")
            .arg(&root)
            .env_remove("LC_ALL")
            .env_remove("LC_MESSAGES")
            .env("LANG", lang)
            .env("NO_COLOR", "1");
        if let Some(all) = all {
            command.env("LC_ALL", all);
        }
        if let Some(explicit) = explicit {
            command.arg("--lang").arg(explicit);
        }
        let output = command.output().unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{stdout}\n{stderr}");
        assert!(
            stdout.contains(&format!(
                "articles are looked for in {expected}, in that order"
            )),
            "LC_ALL={all:?}, LANG={lang:?}, --lang={explicit:?}: {stdout}"
        );
        assert!(stdout.contains("nothing was asked: --dry-run"));
        assert_eq!(std::fs::read(&source_path).unwrap(), bytes);
        assert!(!root.join("catalog.json").exists());
    }
    std::fs::remove_dir_all(root).unwrap();
}
