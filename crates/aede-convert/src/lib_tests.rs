use super::*;
use std::fs;

fn write(path: &Path, data: &[u8]) -> Result<(), String> {
    fs::write(path, data).map_err(|e| e.to_string())
}

#[test]
fn fast_resume_still_admits_the_source_and_rejects_empty_files() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("original");
    let relative = Path::new("output.ext");
    let target = dir.path().join(relative);
    write(&source, b"source").unwrap();
    write(&target, b"prior").unwrap();
    let fast = |allow: bool| {
        run(
            &source,
            dir.path(),
            relative,
            Options::default(),
            |_| allow.then_some(()).ok_or("rejected".into()),
            |_, _| panic!("unexpected encoder"),
        )
    };
    assert_eq!(fast(true), Ok(Wrote::Skipped));
    assert_eq!(fast(false).unwrap_err(), "rejected");
    write(&target, b"").unwrap();
    assert!(fast(true).unwrap_err().contains("empty"));
}

#[test]
fn checked_resume_requires_a_fresh_verified_recipe_without_overwriting() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("original");
    write(&source, b"source").unwrap();
    let relative = Path::new("sub/output.ext");
    let convert = |bytes: &[u8], replace| {
        run(
            &source,
            dir.path(),
            relative,
            Options {
                verify_existing: true,
                replace,
                ..Default::default()
            },
            |_| Ok(()),
            |path, verify| {
                assert!(verify);
                assert_eq!(path.extension().unwrap(), "ext");
                write(path, bytes)
            },
        )
    };
    assert_eq!(convert(b"first", false), Ok(Wrote::Copied));
    assert_eq!(convert(b"first", false), Ok(Wrote::Skipped));
    assert!(convert(b"other", false).unwrap_err().contains("differs"));
    assert_eq!(fs::read(dir.path().join(relative)).unwrap(), b"first");
    assert_eq!(convert(b"other", true), Ok(Wrote::Copied));
    assert_eq!(fs::read(dir.path().join(relative)).unwrap(), b"other");
}

#[test]
fn empty_output_encoder_failure_or_source_change_preserves_an_existing_file() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("original");
    write(&source, b"source").unwrap();
    let relative = Path::new("output");
    let target = dir.path().join(relative);
    write(&target, b"keep").unwrap();
    for mode in 0..3 {
        let result = run(
            &source,
            dir.path(),
            relative,
            Options {
                replace: true,
                ..Default::default()
            },
            |_| Ok(()),
            |path, _| {
                write(path, if mode == 0 { b"" } else { b"new" })?;
                match mode {
                    1 => Err("encoder failed".into()),
                    2 => write(&source, b"revised"),
                    _ => Ok(()),
                }
            },
        );
        assert!(result.is_err());
        assert_eq!(fs::read(&target).unwrap(), b"keep");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }
}

#[test]
fn concurrent_publication_is_not_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("original");
    write(&source, b"source").unwrap();
    let relative = Path::new("output");
    let target = dir.path().join(relative);
    let result = run(
        &source,
        dir.path(),
        relative,
        Options::default(),
        |_| Ok(()),
        |path, _| {
            write(path, b"ours")?;
            write(&target, b"theirs")
        },
    );
    assert!(result.is_err());
    assert_eq!(fs::read(target).unwrap(), b"theirs");
}

#[test]
fn replacing_a_derivative_preserves_a_competing_write_during_encoding() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("original");
    let relative = Path::new("output");
    let target = dir.path().join(relative);
    write(&source, b"input").unwrap();
    for existing in [false, true] {
        if existing {
            write(&target, b"prior").unwrap();
        }
        let result = run(
            &source,
            dir.path(),
            relative,
            Options {
                replace: true,
                ..Default::default()
            },
            |_| Ok(()),
            |path, _| {
                write(path, b"our output")?;
                write(&target, b"competing export")
            },
        );
        assert!(result.is_err());
        assert_eq!(fs::read(&target).unwrap(), b"competing export");
    }
}

#[test]
fn a_checked_resume_does_not_recreate_a_target_removed_during_encoding() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("original");
    let relative = Path::new("output");
    let target = dir.path().join(relative);
    write(&source, b"input").unwrap();
    write(&target, b"prior").unwrap();
    let result = run(
        &source,
        dir.path(),
        relative,
        Options {
            verify_existing: true,
            ..Default::default()
        },
        |_| Ok(()),
        |path, _| {
            write(path, b"encoded")?;
            fs::remove_file(&target).map_err(|e| e.to_string())
        },
    );
    assert!(result.is_err());
    assert!(!target.exists());
}

#[test]
fn comparison_rechecks_the_output_after_a_long_source_confirmation() {
    let dir = tempfile::tempdir().unwrap();
    let stage = dir.path().join("encoded");
    let target = dir.path().join("prior");
    write(&stage, b"encoded").unwrap();
    write(&target, b"encoded").unwrap();
    let result = check_existing_derivative(
        &stage,
        &target,
        || write(&target, b"replacement"),
        "mismatch",
    );
    assert!(result.is_err());
    assert_eq!(fs::read(target).unwrap(), b"replacement");
}

#[test]
fn a_substituted_staging_directory_cannot_certify_an_existing_output() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("original");
    let relative = Path::new("output");
    let target = dir.path().join(relative);
    write(&source, b"input").unwrap();
    write(&target, b"unrelated").unwrap();
    let result = run(
        &source,
        dir.path(),
        relative,
        Options {
            verify_existing: true,
            ..Default::default()
        },
        |_| Ok(()),
        |path, _| {
            write(path, b"actual encoding")?;
            let parent = path.parent().unwrap();
            fs::rename(parent, dir.path().join("detached")).unwrap();
            fs::create_dir(parent).unwrap();
            write(path, b"unrelated")
        },
    );
    assert!(result.is_err());
    assert_eq!(fs::read(target).unwrap(), b"unrelated");
}
