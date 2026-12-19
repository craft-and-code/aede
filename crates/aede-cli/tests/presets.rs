//! Real CLI interoperability without a catalogue, player or network.
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
};
struct Library(PathBuf);
impl Library {
    fn new(name: &str) -> Self {
        Self(std::env::temp_dir().join(format!(
                "aede_cli_presets_{name}_{}_{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            )))
    }
    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_aede"))
            .args(args)
            .env("AEDE_PRESETS_DIR", &self.0)
            .env("NO_COLOR", "1")
            .output()
            .unwrap()
    }
}
impl Drop for Library {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
#[test]
fn portable_presets_work_without_catalogue_and_need_explicit_deletion() {
    let library = Library::new("roundtrip");
    let listed = library.run(&["presets", "--json"]);
    assert!(
        listed.status.success(),
        "{}",
        String::from_utf8_lossy(&listed.stderr)
    );
    assert!(!library.0.exists());
    let exported = library.run(&["presets", "export", "builtin-protected"]);
    assert!(exported.status.success());
    fs::create_dir_all(&library.0).unwrap();
    let path = library.0.join("import.json");
    fs::write(&path, exported.stdout).unwrap();
    // Imported copies need a user-owned name, since built-in names are reserved.
    let text = fs::read_to_string(&path)
        .unwrap()
        .replace("Peak protection", "Desk protection");
    fs::write(&path, text).unwrap();
    let imported = library.run(&["presets", "import", path.to_str().unwrap()]);
    assert!(
        imported.status.success(),
        "{}",
        String::from_utf8_lossy(&imported.stderr)
    );
    let result = library.run(&["presets", "profile", "user-1"]);
    assert!(result.status.success());
    assert!(String::from_utf8_lossy(&result.stdout).contains("ceiling_db"));
    assert!(
        !library
            .run(&["presets", "delete", "user-1"])
            .status
            .success()
    );
    assert!(
        library
            .run(&["presets", "rename", "user-1", "Living room"])
            .status
            .success()
    );
    assert!(
        library
            .run(&["presets", "delete", "user-1", "--yes"])
            .status
            .success()
    );
    assert!(
        !library
            .run(&["presets", "profile", "user-1"])
            .status
            .success()
    );
}
#[test]
fn preset_import_refuses_a_repeated_profile_setting_without_saving() {
    let library = Library::new("ambiguous_import");
    fs::create_dir_all(&library.0).unwrap();
    let path = library.0.join("import.json");
    fs::write(
        &path,
        r#"{"format":"aede-dsp-preset","version":1,"name":"Desk","profile":{"version":1,"normalize":"off","bass":0,"treble":0,"preamp":12,"preamp":0}}"#,
    )
    .unwrap();

    let imported = library.run(&["presets", "import", path.to_str().unwrap()]);
    assert!(!imported.status.success());
    assert!(String::from_utf8_lossy(&imported.stderr).contains("duplicate JSON field"));
    assert!(!library.0.join("library.json").exists());
}
#[test]
fn preset_playback_rejects_conflicting_options_before_opening_output() {
    let library = Library::new("options");
    for extra in [
        vec!["--dsp-profile", "unused.json"],
        vec!["--normalize", "track"],
        vec!["--list-devices"],
        vec!["--playback", "bit-perfect"],
    ] {
        let mut args = vec!["play", "--dsp-preset", "builtin-neutral"];
        args.extend(extra);
        let result = library.run(&args);
        assert!(!result.status.success());
        let error = String::from_utf8_lossy(&result.stderr);
        assert!(
            !error.contains("output device"),
            "must reject conflicting options first: {error}"
        );
    }
}

#[test]
fn autoeq_import_creates_one_attributed_protected_preset_and_rejects_bad_input() {
    let library = Library::new("autoeq");
    fs::create_dir_all(&library.0).unwrap();
    let path = library.0.join("studio.txt");
    fs::write(
        &path,
        "Preamp: -5 dB\nFilter 1: ON PK Fc 900 Hz Gain 3 dB Q 1.25",
    )
    .unwrap();
    let out = library.run(&[
        "presets",
        "import-autoeq",
        "Studio example",
        path.to_str().unwrap(),
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out = library.run(&["presets", "profile", "user-1"]);
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    let profile = aede_audio::playback::PlaybackProfile::from_json(&text).unwrap();
    assert_eq!(profile.preamp, -5.);
    assert_eq!(profile.effects.ceiling_db, Some(-1.));
    assert_eq!(profile.effects.equalizer.bands[0].frequency_hz, 900.);
    assert_eq!(
        profile.corrections[0]
            .as_ref()
            .unwrap()
            .metadata
            .name
            .as_deref(),
        Some("Studio example")
    );
    fs::write(
        &path,
        "Preamp: -30 dB\nFilter 1: ON PK Fc 900 Hz Gain 3 dB Q 1.25",
    )
    .unwrap();
    assert!(
        !library
            .run(&[
                "presets",
                "import-autoeq",
                "Bad example",
                path.to_str().unwrap()
            ])
            .status
            .success()
    );
    assert!(
        !library
            .run(&["presets", "profile", "user-2"])
            .status
            .success()
    );
    assert_eq!(
        library.run(&["presets", "profile", "user-1"]).stdout,
        text.as_bytes()
    );
}

#[path = "support/autoeq.rs"]
mod catalogue_support;
#[test]
fn catalogue_search_and_preset_download_reuse_a_shared_offline_cache_and_exact_revision() {
    let library = Library::new("autoeq-cache");
    let mut catalogue =
        aede_autoeq::Catalogue::at(library.0.join("autoeq-cache"), catalogue_support::Transport);
    catalogue.search("hd 650", 0, false).unwrap();
    catalogue.download(0, aede_autoeq::DATA_REVISION).unwrap();
    let searched = library.run(&["presets", "search-autoeq", "hd 650", "--json"]);
    assert!(
        searched.status.success(),
        "{}",
        String::from_utf8_lossy(&searched.stderr)
    );
    assert!(String::from_utf8_lossy(&searched.stdout).contains(aede_autoeq::DATA_REVISION));
    let downloaded = library.run(&[
        "presets",
        "download-autoeq",
        aede_autoeq::DATA_REVISION,
        "0",
        "Studio example",
    ]);
    assert!(
        downloaded.status.success(),
        "{}",
        String::from_utf8_lossy(&downloaded.stderr)
    );
    let exported = library.run(&["presets", "export", "user-1"]);
    assert!(exported.status.success());
    let exported = String::from_utf8_lossy(&exported.stdout);
    assert!(exported.contains(aede_autoeq::DATA_REVISION));
    assert!(exported.contains("Copyright (c) 2018-2022 Jaakko Pasanen"));
    let before = fs::read(library.0.join("library.json")).unwrap();
    let bad = library.run(&["presets", "download-autoeq", "master", "0", "Other example"]);
    assert!(!bad.status.success());
    assert_eq!(fs::read(library.0.join("library.json")).unwrap(), before);
}

#[test]
fn inspection_is_shared_clock_specific_json_without_creating_a_library() {
    let library = Library::new("inspect");
    let result = library.run(&["presets", "inspect", "builtin-protected", "48000"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let view = aede_core::json::parse(std::str::from_utf8(&result.stdout).unwrap()).unwrap();
    let effects = view.get("effects").unwrap();
    assert_eq!(effects.get("sample_rate").unwrap().as_u64(), Some(48000));
    assert_eq!(
        effects
            .get("crossfeed_presets")
            .unwrap()
            .as_arr()
            .unwrap()
            .len(),
        3
    );
    assert_eq!(
        effects.get("limiter_latency_frames").unwrap().as_u64(),
        Some(304)
    );
    assert!(!library.0.exists());
    assert!(
        !library
            .run(&["presets", "inspect", "builtin-protected", "7999"])
            .status
            .success()
    );
}
