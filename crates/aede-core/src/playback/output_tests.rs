use super::{OutputChange, OutputError, OutputFormat, OutputSession};

#[test]
fn raw_output_refuses_an_unlabelled_multichannel_layout() {
    let mut output = OutputSession::new();
    let unknown = OutputFormat::new(48_000, 6).expect("format");
    assert!(matches!(
        output.prepare(unknown),
        Err(OutputError::InvalidLayout)
    ));
}

#[cfg(unix)]
#[test]
fn output_keeps_one_process_for_matching_tracks_and_reopens_for_a_new_format() {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "aede_output_{}_{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&root).unwrap();
    let program = root.join("sink");
    std::fs::write(
        &program,
        "#!/bin/sh\nprintf x >> \"$0.count\"\ncat >> \"$0.data\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();

    let mut output = OutputSession::with_program(program.clone());
    let stereo = OutputFormat::new(44_100, 2).unwrap();
    let stereo_48k = OutputFormat::new(48_000, 2).unwrap();
    let mono = OutputFormat::new(48_000, 1).unwrap();
    assert_eq!(output.prepare(stereo).unwrap(), OutputChange::Opened);
    let first_id = output.process_id().unwrap();
    output.write_all(b"first track").unwrap();
    assert_eq!(output.prepare(stereo).unwrap(), OutputChange::Reused);
    assert_eq!(output.process_id(), Some(first_id));
    output.write_all(b"second track").unwrap();
    assert_eq!(
        output.prepare(stereo_48k).unwrap(),
        OutputChange::ReopenedForFormat
    );
    output.write_all(b"third track").unwrap();
    assert_eq!(
        output.prepare(mono).unwrap(),
        OutputChange::ReopenedForFormat
    );
    output.write_all(b"fourth track").unwrap();
    output.finish().unwrap();
    assert_eq!(output.format(), None);
    assert_eq!(
        std::fs::read(program.with_extension("count")).unwrap(),
        b"xxx"
    );
    assert_eq!(
        std::fs::read(program.with_extension("data")).unwrap(),
        b"first tracksecond trackthird trackfourth track"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[test]
fn preparing_output_refuses_an_observed_exit_with_open_input_for_any_next_format() {
    use std::os::unix::fs::PermissionsExt;

    let directory = crate::store_lock::test_support::Directory::new("output-early-exit");
    let initial = OutputFormat::new(44_100, 2).unwrap();
    let mut failures = Vec::new();
    for next in [initial, OutputFormat::new(48_000, 2).unwrap()] {
        for exit in [0, 7] {
            let program = directory.path().join("sink");
            std::fs::write(&program, format!("#!/bin/sh\nexit {exit}\n")).unwrap();
            std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
            let mut output = OutputSession::with_program(program);
            output.prepare(initial).unwrap();
            // Wait only on this owned child, keeping the PCM input open.
            output.process.as_mut().unwrap().wait().unwrap();
            let result = output.prepare(next);
            let refused = match &result {
                Err(OutputError::Device(error)) if exit == 0 => {
                    error.kind() == std::io::ErrorKind::BrokenPipe
                }
                Err(OutputError::Exit(status)) if exit != 0 => status.code() == Some(exit),
                _ => false,
            };
            if !refused || output.process_id().is_some() || output.format().is_some() {
                failures.push(format!("exit={exit}, next={next:?}: {result:?}"));
            }
            output.abort().unwrap();
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[cfg(unix)]
#[test]
fn an_output_already_exited_with_open_input_cannot_begin_or_finish_a_drain() {
    use std::os::unix::fs::PermissionsExt;

    let directory = crate::store_lock::test_support::Directory::new("output-drain-early-exit");
    let program = directory.path().join("sink");
    std::fs::write(&program, "#!/bin/sh\nexit 0\n").unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
    let format = OutputFormat::new(44_100, 2).unwrap();
    for finish in [false, true] {
        let mut output = OutputSession::with_program(program.clone());
        output.prepare(format).unwrap();
        assert!(output.process.as_mut().unwrap().wait().unwrap().success());
        assert!(output.input.is_some());
        let result = if finish {
            output.finish()
        } else {
            output.begin_drain()
        };
        assert!(
            matches!(result, Err(OutputError::Device(error)) if error.kind() == std::io::ErrorKind::BrokenPipe)
        );
        assert!(output.process_id().is_none());
        assert!(output.format().is_none());
    }
}
