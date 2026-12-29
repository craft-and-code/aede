use super::*;

#[test]
fn m0_audit_superscript_windows_devices_are_adapted_as_reserved_names() {
    let mut failures = Vec::new();
    for prefix in ["COM", "LPT", "com", "lpt"] {
        for digit in ['¹', '²', '³'] {
            let device = format!("{prefix}{digit}");
            for extension in ["", ".flac", ".album.flac", ".extensiontoolong"] {
                let name = format!("{device}{extension}");
                let expected = format!("{device}_{extension}");
                if adapt(&name).as_deref() != Some(expected.as_str()) {
                    failures.push(format!("{name:?} must become {expected:?}"));
                }
                assert_eq!(adapt(&expected), None, "an adapted name remains stable");
            }
            let exposed = format!("{device}{}é", " ".repeat(MAX_COMPONENT - device.len()));
            let expected = format!("{device}_");
            if adapt(&exposed).as_deref() != Some(expected.as_str()) {
                failures.push(format!("shortening must not expose reserved {device:?}"));
            }
        }
    }
    for name in [
        "COM⁴.flac",
        "LPT⁹",
        "COM10.flac",
        "XCOM¹.flac",
        "LPT²music.flac",
    ] {
        assert_eq!(
            adapt(name),
            None,
            "only the documented device spelling is reserved"
        );
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn a_name_a_player_accepts_is_left_alone() {
    // Adapting a name that did not need it would make the copy differ from
    // the library for no reason, and `None` is what tells the caller there
    // is nothing to report.
    for name in [
        "01 Crazy Train.flac",
        "Blizzard of Ozz",
        "Café Bleu",
        "AC-DC",
        "folder.jpg",
    ] {
        assert_eq!(adapt(name), None, "{name} needed no change");
    }
}

#[test]
fn the_punctuation_a_card_refuses_is_replaced() {
    assert_eq!(
        adapt("Where Is My Mind?.flac").as_deref(),
        Some("Where Is My Mind_.flac")
    );
    assert_eq!(
        adapt("Symphony No. 5: Allegro.flac").as_deref(),
        Some("Symphony No. 5_ Allegro.flac")
    );
    assert_eq!(adapt("AC/DC"), None, "the separator never reaches here");
    assert_eq!(
        adapt("a\"b<c>d|e*f.flac").as_deref(),
        Some("a_b_c_d_e_f.flac")
    );
}

#[test]
fn a_trailing_dot_or_space_is_taken_off_rather_than_replaced() {
    // The call succeeds and the name comes back without it, so the copy
    // can never find the file it just wrote. Trimmed, because a trailing
    // space carries nothing anyone wants to keep.
    assert_eq!(adapt("Vol. 2 ").as_deref(), Some("Vol. 2"));
    assert_eq!(adapt("Greatest Hits.").as_deref(), Some("Greatest Hits"));
    assert_eq!(adapt("...").as_deref(), Some("_"));
}

#[test]
fn a_device_name_is_refused_whatever_the_extension() {
    // `NUL.flac` cannot be created on a FAT volume: the reserved word is
    // the stem, not the whole name.
    assert_eq!(adapt("NUL.flac").as_deref(), Some("NUL_.flac"));
    assert_eq!(adapt("con.mp3").as_deref(), Some("con_.mp3"));
    assert_eq!(adapt("COM1").as_deref(), Some("COM1_"));
    assert_eq!(adapt("Nullify.flac"), None, "only the exact word");
}

#[test]
fn a_device_name_stays_reserved_before_multiple_or_long_extensions() {
    for (name, adapted) in [
        ("CON.foo.bar", "CON_.foo.bar"),
        ("aux.log.txt", "aux_.log.txt"),
        ("NUL.abcdefghijklmn", "NUL_.abcdefghijklmn"),
        ("COM1.album.flac", "COM1_.album.flac"),
    ] {
        assert_eq!(adapt(name).as_deref(), Some(adapted), "{name}");
    }
    for name in [
        "Concert.foo.bar",
        "Nullify.abcdefghijklmn",
        "Vol. 1 Live.flac",
    ] {
        assert_eq!(adapt(name), None, "{name} is not a reserved device");
    }
}

#[test]
fn portable_names_adapt_console_devices_and_reserved_stems_with_spaces() {
    for (name, expected) in [
        ("CONIN$", "CONIN$_"),
        ("conout$.flac", "conout$_.flac"),
        ("NUL .flac", "NUL_ .flac"),
        ("aux   .liner.txt", "aux_   .liner.txt"),
    ] {
        assert_eq!(adapt(name).as_deref(), Some(expected), "{name}");
        assert!(!windows_component_keeps_spelling(name), "{name}");
        assert_eq!(adapt(expected), None, "{expected}");
    }
    for ordinary in ["conout$ live.flac", "NUL remaster.flac", "AUX 1.txt"] {
        assert_eq!(adapt(ordinary), None, "{ordinary}");
    }
    let long = format!("CON{}.flac", " ".repeat(MAX_COMPONENT));
    let shortened = adapt(&long).unwrap();
    assert!(shortened.starts_with("CON_"));
    assert!(shortened.ends_with(".flac"));
    assert!(shortened.len() <= MAX_COMPONENT);
    assert_eq!(adapt(&shortened), None);
}

#[test]
fn an_overlong_name_keeps_its_extension() {
    // Cutting the tail would take the extension with it, and a player that
    // sorts by extension would lose the track entirely.
    let long = format!("{}.flac", "a".repeat(300));
    let adapted = adapt(&long).expect("too long to write");
    assert!(adapted.len() <= MAX_COMPONENT, "{}", adapted.len());
    assert!(adapted.ends_with(".flac"), "{adapted}");
}

#[test]
fn a_name_is_cut_on_a_character_and_not_in_the_middle_of_one() {
    // Every "é" is two bytes: a limit counted in bytes lands inside one
    // every other time, and the result would not be a string at all.
    for extra in 0..4 {
        let long = format!("{}{}.flac", "é".repeat(200), "x".repeat(extra));
        let adapted = adapt(&long).expect("too long");
        assert!(adapted.len() <= MAX_COMPONENT);
        assert!(adapted.ends_with(".flac"));
    }
}

#[test]
fn shortening_does_not_expose_a_trailing_dot_or_space() {
    let prefix = "é".repeat(127);
    for ending in ['.', ' '] {
        let name = format!("{prefix}{ending}é");
        let adapted = adapt(&name).expect("the component exceeds the byte limit");
        assert_eq!(adapted, prefix);
        assert!(adapted.len() <= MAX_COMPONENT);
        assert_eq!(adapt(&adapted), None, "an adapted name stays acceptable");
    }
    let name = format!("{prefix}.flac");
    let adapted = adapt(&name).expect("the component exceeds the byte limit");
    assert!(adapted.len() <= MAX_COMPONENT);
    assert!(adapted.ends_with(".flac"));
    assert_eq!(adapt(&adapted), None);

    for name in [
        format!("CON{}x", " ".repeat(252)),
        format!("CON{}é", " ".repeat(251)),
    ] {
        let adapted = adapt(&name).expect("the component exceeds the byte limit");
        assert_eq!(adapted, "CON_");
        assert_eq!(adapt(&adapted), None);
    }
    for name in [
        format!("CON.{}.flac", "é".repeat(127)),
        format!("NUL.{}", "é".repeat(127)),
        format!("COM1.{}.extensiontoolong", "a".repeat(250)),
    ] {
        let adapted = adapt(&name).expect("the component needs adaptation");
        assert!(adapted.len() <= MAX_COMPONENT);
        assert_eq!(adapt(&adapted), None, "{adapted}");
    }
}

#[test]
fn not_every_dot_ends_a_name() {
    // `Vol. 1: Live` holds a dot that introduces no extension. Taking the
    // last one regardless made the stem `Vol` and the extension ` 1_ Live`,
    // and the counter landed inside the title: `Vol (2). 1_ Live`.
    assert_eq!(split_extension("Vol. 1_ Live"), ("Vol. 1_ Live", ""));
    assert_eq!(
        split_extension("01 Crazy Train.flac"),
        ("01 Crazy Train", ".flac")
    );
    assert_eq!(split_extension("no dot at all"), ("no dot at all", ""));
    assert_eq!(split_extension(".hidden"), (".hidden", ""));
    // A long run after the dot is a sentence, not an extension.
    assert_eq!(
        split_extension("Symphony No. 5 in C minor"),
        ("Symphony No. 5 in C minor", "")
    );
}

#[test]
fn two_names_that_became_one_are_told_apart() {
    // "Vol. 1: Live" and "Vol. 1? Live" both adapt to the same string, and
    // a copy that merged two albums into one folder would be worse than
    // one that refused.
    let mut taken = BTreeSet::new();
    assert_eq!(make_unique("Vol. 1_ Live", &mut taken), "Vol. 1_ Live");
    assert_eq!(make_unique("Vol. 1_ Live", &mut taken), "Vol. 1_ Live (2)");
    assert_eq!(make_unique("Vol. 1_ Live", &mut taken), "Vol. 1_ Live (3)");
    // The counter goes before the extension, so the file stays playable.
    assert_eq!(make_unique("a.flac", &mut taken), "a.flac");
    assert_eq!(make_unique("a.flac", &mut taken), "a (2).flac");
    // And a title whose own dot is not an extension keeps its shape: the
    // counter goes at the end, not inside it. Three are already taken
    // above, so this one is the fourth.
    assert_eq!(make_unique("Vol. 1_ Live", &mut taken), "Vol. 1_ Live (4)");
}

#[test]
fn probing_names_does_not_recreate_a_missing_destination() {
    let dir = crate::store_lock::test_support::Directory::new("missing-name-probe");
    let destination = dir.path().join("player").join("Music");

    assert!(restricts_names(&destination));
    assert!(!dir.path().join("player").exists());
}

#[test]
fn probing_names_preserves_existing_user_files() {
    let dir = std::env::temp_dir().join(format!("aede_copy_name_probe_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let sentinel = dir.join("aede-name-probe?.tmp");
    if std::fs::write(&sentinel, b"keep this").is_ok() {
        restricts_names(&dir);
        assert_eq!(std::fs::read(&sentinel).unwrap(), b"keep this");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn collision_suffixes_fit_the_component_limit() {
    let name = format!("{}.flac", "x".repeat(250));
    let mut taken = BTreeSet::new();
    make_unique(&name, &mut taken);
    let second = make_unique(&name, &mut taken);
    assert!(second.len() <= MAX_COMPONENT);
    assert_ne!(second, name);
    assert!(second.ends_with(".flac"));
}
