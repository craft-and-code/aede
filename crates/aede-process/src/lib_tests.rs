use super::*;

#[test]
fn verbose_tools_cannot_exhaust_the_diagnostic_buffer() {
    let mut stream = &vec![b'x'; 200_000][..];
    assert_eq!(diagnostic_tail(&mut stream).unwrap().len(), 4096);
    assert!(stream.is_empty());
}

#[test]
fn errors_name_the_tool_and_skip_blank_lines_and_banners() {
    assert_eq!(
        failure("check", b"banner\nfirst\n\nlast\n"),
        "check: first; last"
    );
    assert_eq!(
        failure("check", b"\r\n  "),
        "check failed without saying why"
    );
}

#[test]
fn a_missing_program_is_reported_without_reading_user_input() {
    let mut cmd = Command::new("aede-intentionally-missing-executable-83ef2");
    assert!(
        run(&mut cmd, "checker")
            .unwrap_err()
            .starts_with("checker could not be run")
    );
}

#[cfg(unix)]
#[test]
fn capture_separates_streams_and_preserves_a_failed_status() {
    let output = capture(
        Command::new("/bin/sh").args(["-c", "printf ok; printf err >&2; exit 7"]),
        "fixture",
        2,
        3,
        std::time::Duration::from_secs(3),
        || Ok(()),
    )
    .unwrap();
    assert_eq!(output.stdout, b"ok");
    assert_eq!(output.stderr, b"err");
    assert_eq!(output.status.code(), Some(7));
}

#[cfg(unix)]
#[test]
fn capture_enforces_both_limits_and_reaps_cancelled_and_slow_helpers() {
    use std::time::Duration;
    let run = |cmd, deadline, check: fn() -> Result<(), String>| {
        capture(
            Command::new("/bin/sh").args(["-c", cmd]),
            "fixture",
            16,
            8,
            deadline,
            check,
        )
        .unwrap_err()
    };
    for cmd in ["printf '%017d' 1", "printf '%09d' 1 >&2"] {
        assert!(run(cmd, Duration::from_secs(2), || Ok(())).contains("exceeds"));
    }
    assert!(run("exec sleep 8", Duration::from_millis(40), || Ok(())).contains("timed out"));
    assert_eq!(
        run("exec sleep 8", Duration::from_secs(3), || Err(
            "cancel".into()
        )),
        "cancel"
    );
}
