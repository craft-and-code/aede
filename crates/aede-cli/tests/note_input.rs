//! Piped note text retains its complete UTF-8 representation.

#[path = "annotation_command_support/mod.rs"]
#[allow(dead_code)]
mod support;

use aede_core::user::LOCAL_USER;
use std::io::Write;
use std::process::{Command, Stdio};
use support::PersonalLibrary;

#[test]
fn oversized_note_files_are_refused_before_replacing_the_existing_note() {
    let library = PersonalLibrary::new();
    let input = library.dir.join("oversized.md");
    std::fs::File::create(&input)
        .unwrap()
        .set_len(aede_core::user::USER_MAX_BYTES as u64 + 1)
        .unwrap();
    let before = library.bytes();
    let result = library.run(&[
        "note",
        &library.track.to_token(),
        "--file",
        input.to_str().unwrap(),
    ]);
    let error = String::from_utf8_lossy(&result.stderr);
    assert!(!result.status.success());
    assert!(
        error.contains("note text exceeds the 64 MiB input limit"),
        "{error}"
    );
    assert_eq!(library.bytes(), before);
}

#[test]
#[cfg(unix)]
fn a_named_note_source_must_be_an_ordinary_file() {
    let library = PersonalLibrary::new();
    let before = library.bytes();
    let result = library.run(&["note", &library.track.to_token(), "--file", "/dev/null"]);
    let error = String::from_utf8_lossy(&result.stderr);
    assert!(!result.status.success());
    assert!(error.contains("source is not an ordinary file"), "{error}");
    assert_eq!(library.bytes(), before);
}

#[test]
fn piped_notes_preserve_trailing_blank_lines_and_crlf() {
    let library = PersonalLibrary::new();
    for text in ["# Heading\n\nBody\n\n", "# Heading\r\n\r\nBody\r\n"] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_aede"))
            .args(["note", &library.track.to_token(), "--file", "-"])
            .arg(format!("--data={}", library.dir.display()))
            .env("NO_COLOR", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            library
                .data()
                .find(LOCAL_USER, &library.track)
                .unwrap()
                .note
                .as_deref(),
            Some(text)
        );
    }
}
