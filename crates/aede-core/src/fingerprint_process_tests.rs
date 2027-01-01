use super::*;

#[cfg(unix)]
#[test]
fn interactive_fingerprinting_reaps_timed_out_and_cancelled_helpers() {
    use std::os::unix::fs::PermissionsExt;
    use std::time::Instant;
    let folder = super::super::test_support::AudioFolder::new();
    let path = folder.tone("tone.wav", 1, false);
    let program = folder.path().join("fpcalc-fixture");
    std::fs::write(&program, "#!/bin/sh\nexec sleep 30\n").unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
    let started = Instant::now();
    assert!(
        of_checked(&program, &path, Duration::from_millis(50), || Ok(()))
            .unwrap_err()
            .contains("timed out")
    );
    assert!(started.elapsed() < Duration::from_secs(5));
    let mut calls = 0;
    assert_eq!(
        of_checked(&program, &path, Duration::from_secs(5), || {
            calls += 1;
            if calls > 1 {
                Err("retired".into())
            } else {
                Ok(())
            }
        })
        .unwrap_err(),
        "retired"
    );
    std::fs::write(
        &program,
        "#!/bin/sh\nprintf 'DURATION=1\nFINGERPRINT=AQAA\n'\n",
    )
    .unwrap();
    assert_eq!(
        of_checked(&program, &path, Duration::from_secs(5), || Ok(()))
            .unwrap()
            .data,
        "AQAA"
    );
}
