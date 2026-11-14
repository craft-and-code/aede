use super::*;

#[path = "fingerprint_test_support.rs"]
mod test_support;
use test_support::AudioFolder;

#[test]
fn malformed_fractional_durations_cannot_identify_a_recording() {
    for duration in [
        "183.NaN",
        "183.4.5",
        "183.",
        "183.-4",
        "+183",
        "NaN",
        "inf",
        "4294967296",
    ] {
        let output = format!("DURATION={duration}\nFINGERPRINT=AQAA\n");
        assert!(read_fpcalc(&output).is_err(), "duration: {duration}");
    }
}

#[test]
fn a_duplicate_field_makes_the_helper_output_ambiguous() {
    assert!(read_fpcalc("DURATION=183\nDURATION=30\nFINGERPRINT=AQAA\n").is_err());
    assert!(read_fpcalc("DURATION=183\nFINGERPRINT=AQAA\nFINGERPRINT=AAAA\n").is_err());
}

#[test]
fn fingerprinting_requires_a_local_regular_file_before_running_a_helper() {
    let folder = AudioFolder::new();
    for path in [
        std::path::Path::new("file:///aede-missing.flac"),
        folder.path(),
    ] {
        let error =
            of(std::path::Path::new("aede-never-run"), path).expect_err("not a local regular file");
        assert!(error.contains("local regular file"), "{error}");
    }
    #[cfg(unix)]
    {
        let error = of(
            std::path::Path::new("aede-never-run"),
            std::path::Path::new("/dev/null"),
        )
        .expect_err("not a regular file");
        assert!(error.contains("local regular file"), "{error}");
    }
}

#[test]
fn fpcalc_states_its_own_duration_and_it_wins() {
    // It measured what it decoded; the catalog holds what a header claims,
    // and a file where the two disagree is exactly what this feature is for.
    let found = read_fpcalc("DURATION=183\nFINGERPRINT=AQAAcxUmUaEk\n").expect("a fingerprint");
    assert_eq!(found.data, "AQAAcxUmUaEk");
    assert_eq!(found.seconds, 183);

    // Order is not promised, and a fractional duration must not read as none.
    let other = read_fpcalc("FINGERPRINT=AQAA\nDURATION=183.4\n").expect("a fingerprint");
    assert_eq!(other.seconds, 183);
}

#[test]
fn an_empty_answer_is_a_refusal_and_never_an_empty_fingerprint() {
    // The guard that matters: a blank fingerprint sent to AcoustID asks it to
    // match silence against its whole index, and whatever comes back would be
    // filed against this file as though somebody had identified it.
    assert!(read_fpcalc("DURATION=183\n").is_err());
    assert!(read_fpcalc("").is_err());

    // And a fingerprint with no length is refused too, because the lookup
    // needs both and a zero would be sent as a real number.
    assert!(read_fpcalc("FINGERPRINT=AQAA\nDURATION=0\n").is_err());
}

#[test]
fn missing_helper_guidance_names_fpcalc_and_installation() {
    let guidance = missing();
    assert!(guidance.contains("fpcalc"));
    assert!(guidance.contains("brew install chromaprint"));
    assert!(guidance.contains("apt install libchromaprint-tools"));
    assert!(!guidance.contains("ffmpeg"));
}

#[test]
fn a_real_file_fingerprints_the_same_way_twice() {
    let Some(program) = find() else {
        eprintln!("skipped: fpcalc is not installed");
        return;
    };
    let folder = AudioFolder::new();
    let path = folder.tone("tone.wav", 30, false);
    let first = of(&program, &path).expect("a fingerprint");
    assert!(
        first.data.starts_with("AQ"),
        "the AcoustID algorithm marker"
    );
    assert_eq!(first.seconds, 30);
    assert_eq!(first, of(&program, &path).expect("a repeated fingerprint"));
    let nonsense = folder.path().join("nonsense.flac");
    std::fs::write(&nonsense, b"not a FLAC file at all").expect("written");
    assert!(of(&program, &nonsense).is_err());
}

#[test]
fn fpcalc_measures_the_whole_audio_including_changes_after_two_minutes() {
    let Some(program) = find() else {
        eprintln!("skipped: fpcalc is not installed");
        return;
    };
    let folder = AudioFolder::new();
    let mut observed = Vec::new();
    for (name, seconds, changed_tail) in [
        ("short.wav", 30, false),
        ("boundary.wav", 120, false),
        ("past-boundary.wav", 121, false),
        ("complete.wav", 150, false),
        ("changed-tail.wav", 150, true),
    ] {
        let path = folder.tone(name, seconds, changed_tail);
        let original = std::fs::read(&path).expect("the generated source");
        // An explicit complete-input reference, independent of Aède's command
        // construction. The short case also retains the ordinary helper's
        // established output; the distinct tails detect a hidden preview.
        let output = std::process::Command::new(&program)
            .args(["-length", "0"])
            .arg(&path)
            .output()
            .expect("run the reference helper");
        assert!(output.status.success(), "{name}: {:?}", output.stderr);
        let expected = read_fpcalc(&String::from_utf8(output.stdout).expect("text output"))
            .expect("a complete reference fingerprint");
        assert_eq!(
            expected.seconds, seconds,
            "the full source duration: {name}"
        );
        let found = of(&program, &path).expect("the production command");
        assert_eq!(
            std::fs::read(&path).expect("the unchanged source"),
            original,
            "fingerprinting never modifies {name}"
        );
        observed.push((name, expected, found));
    }
    assert_ne!(
        observed[3].1.data, observed[4].1.data,
        "the reference must hear the changed final thirty seconds"
    );
    for (name, expected, found) in observed {
        assert_eq!(found, expected, "the whole source is fingerprinted: {name}");
    }
}
