//! The album shield's CLI worker must use the analysis core, regardless of host tools.
#[path = "annotation_command_support/mod.rs"]
#[allow(dead_code)]
mod support;

#[cfg(unix)]
#[test]
fn album_decode_worker_uses_analysis_core_instead_of_an_installed_flac_program() {
    use std::os::unix::fs::PermissionsExt;
    use std::process::{Command, Stdio};
    let library = support::PersonalLibrary::new();
    let path = library.dir.join("source.flac");
    let original = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../aede-core/tests/fixtures/track.flac"),
    )
    .unwrap();
    std::fs::write(&path, &original).unwrap();
    let mut catalog = library.catalog.clone();
    catalog.files[0].path = path.to_str().unwrap().into();
    catalog.files[0].properties.codec = "flac".into();
    aede_core::store::save(&catalog, &aede_core::store::catalog_path(&library.dir)).unwrap();
    let bin = library.dir.join("bin");
    std::fs::create_dir(&bin).unwrap();
    let marker = library.dir.join("external-was-run");
    let program = bin.join("flac");
    std::fs::write(
        &program,
        b"#!/bin/sh\nprintf called > \"$AEDE_TEST_MARKER\"\nexit 17\n",
    )
    .unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_aede"))
        .args(["check", "--decode-test", "--json"])
        .arg(format!("--data={}", library.dir.display()))
        .env("PATH", &bin)
        .env("AEDE_TEST_MARKER", &marker)
        .env_remove("AEDE_DELEGATED_CHILD")
        .env_remove("AEDE_DELEGATED_DATA_DIR")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value = aede_core::json::parse(&String::from_utf8(output.stdout).unwrap()).unwrap();
    let rows = value.get("files").unwrap().as_arr().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].field_str("status").as_deref(), Some("ok"));
    assert!(
        rows[0]
            .field_str("verifier")
            .unwrap()
            .contains("FlacCompagnon")
    );
    assert!(!marker.exists());
    assert_eq!(std::fs::read(path).unwrap(), original);
}
