//! Tests for [`super`], split out of `args.rs`.
//!
//! Declared there with `#[path]`, so this is still that module's own
//! child and still reaches its private items through `use super::*`.
//! Only the length of a file changed.

use super::*;

fn parse(items: &[&str]) -> Args {
    Args::parse(items.iter().map(|s| s.to_string()))
}

#[test]
fn dop_requires_an_explicit_native_dac_and_neutral_processing() {
    let args = parse(&[
        "play",
        "--dsd-output",
        "dop",
        "--output-device",
        "coreaudio:fixture-UID",
        "album",
    ]);
    assert_eq!(args.positionals, ["album"]);
    assert_eq!(args.dsd_output().unwrap(), DsdOutput::Dop);
    for device in ["wasapi:{fixture-endpoint}", "alsa:hw:CARD=USB,DEV=0"] {
        assert_eq!(
            parse(&[
                "play",
                "album",
                "--dsd-output=dop",
                "--output-device",
                device
            ])
            .dsd_output()
            .unwrap(),
            DsdOutput::Dop
        );
    }
    assert_eq!(
        parse(&["play", "album"]).dsd_output().unwrap(),
        DsdOutput::Pcm
    );
    assert_eq!(
        parse(&["play", "album", "--dsd-output=pcm"])
            .dsd_output()
            .unwrap(),
        DsdOutput::Pcm
    );
    for extra in [
        "--normalize=track",
        "--bass=1",
        "--playback=dsp",
        "--playback=bit-perfect",
        "--lyrics",
    ] {
        assert!(
            parse(&[
                "play",
                "album",
                "--dsd-output=dop",
                "--output-device=coreaudio:fixture-UID",
                extra
            ])
            .dsd_output()
            .is_err(),
            "{extra}"
        );
    }
    for option in [
        "--dsd-output",
        "--dsd-output=",
        "--dsd-output=dsd",
        "--dsd-output=DOP",
    ] {
        assert!(
            parse(&["play", "album", option]).dsd_output().is_err(),
            "{option}"
        );
    }
    for device in [
        None,
        Some("alsa:default"),
        Some("coreaudio:"),
        Some("wasapi:"),
    ] {
        let mut words = vec!["play", "album", "--dsd-output=dop"];
        if let Some(id) = device {
            words.extend(["--output-device", id]);
        }
        assert!(parse(&words).dsd_output().is_err());
    }
    assert!(
        parse(&["play", "--list-devices", "--dsd-output=dop"])
            .lists_playback_devices()
            .is_err()
    );
}

#[test]
fn playback_policy_defaults_to_without_effects_and_retains_neutral_options() {
    for options in [
        vec![],
        vec!["--normalize=off"],
        vec!["--bass=0", "--treble=-0"],
        vec!["--playback=without-effects", "--normalize=off", "--bass=0"],
    ] {
        let mut words = vec!["play", "album"];
        words.extend(options);
        let args = parse(&words);
        assert_eq!(
            args.playback_policy().unwrap(),
            PlaybackPolicy::WithoutEffects
        );
        assert!(args.playback_tone().unwrap().is_flat());
    }
    assert_eq!(
        parse(&["play", "album"]).playback_normalization().unwrap(),
        None
    );
    assert_eq!(
        parse(&["play", "album", "--normalize=off"])
            .playback_normalization()
            .unwrap(),
        Some(NormalizationMode::Off)
    );
}

#[test]
fn explicit_effects_select_dsp_without_overriding_an_explicit_policy() {
    for effect in [
        "--normalize=track",
        "--normalize=album",
        "--bass=12",
        "--treble=-12",
    ] {
        assert_eq!(
            parse(&["play", "album", effect]).playback_policy().unwrap(),
            PlaybackPolicy::Dsp
        );
        for policy in ["without-effects", "bit-perfect"] {
            let args = parse(&[
                "play",
                "album",
                &format!("--playback={policy}"),
                "--output-device=alsa:hw:0,0",
                effect,
            ]);
            assert!(
                args.playback_policy()
                    .unwrap_err()
                    .contains("select --playback=dsp")
            );
        }
    }
    assert_eq!(
        parse(&[
            "play",
            "album",
            "--playback=dsp",
            "--normalize=off",
            "--bass=0"
        ])
        .playback_policy()
        .unwrap(),
        PlaybackPolicy::Dsp
    );
}

#[test]
fn strict_playback_requires_a_named_device_and_accepts_only_neutral_effects() {
    assert!(
        parse(&["play", "album", "--playback=bit-perfect"])
            .playback_policy()
            .unwrap_err()
            .contains("requires an explicit --output-device")
    );
    let args = parse(&[
        "play",
        "--playback",
        "bit-perfect",
        "--output-device",
        "alsa:hw:CARD=0,DEV=0",
        "--normalize",
        "off",
        "--bass",
        "-0",
        "--treble",
        "0",
        "album",
    ]);
    assert_eq!(args.positionals, ["album"]);
    assert_eq!(args.playback_policy().unwrap(), PlaybackPolicy::BitPerfect);
    assert_eq!(
        args.playback_device().unwrap(),
        Some("alsa:hw:CARD=0,DEV=0")
    );
}

#[test]
fn playback_policy_and_effect_values_are_strict_even_without_an_explicit_policy() {
    for option in [
        "--playback",
        "--playback=",
        "--playback=transparent",
        "--playback=off",
        "--normalize",
        "--normalize=",
        "--normalize=loud",
        "--bass",
        "--bass=quiet",
        "--bass=NaN",
        "--bass=inf",
        "--bass=12.1",
        "--treble=-12.1",
        "--output-device",
        "--output-device=",
    ] {
        assert!(
            parse(&["play", "album", option]).playback_policy().is_err(),
            "{option}"
        );
    }
}

#[test]
fn named_output_ids_keep_backend_specific_colons_and_reject_missing_parts() {
    for value in [
        "alsa:hw:0,0",
        "ALSA:hw:CARD=0,DEV=0",
        "coreaudio:BuiltInOutputDevice",
        "wasapi:{device-guid}",
    ] {
        let args = parse(&["play", "--output-device", value, "album"]);
        assert_eq!(args.positionals, ["album"]);
        assert_eq!(args.playback_device().unwrap(), Some(value));
    }
    for value in [
        "",
        "default",
        ":hw:0,0",
        "alsa:",
        "alsa:hw:0,0\n",
        "alsa:hw:0,0\0",
        " alsa:hw:0,0",
        "alsa:hw:0,0 ",
    ] {
        assert!(
            parse(&["play", "album", &format!("--output-device={value}")])
                .playback_device()
                .is_err(),
            "{value:?}"
        );
    }
}

#[test]
fn local_device_listing_refuses_a_selection_values_or_playback_options() {
    assert!(
        parse(&["play", "--list-devices"])
            .lists_playback_devices()
            .unwrap()
    );
    assert!(!parse(&["play", "album"]).lists_playback_devices().unwrap());
    assert!(
        parse(&["play", "album", "--list-devices"])
            .lists_playback_devices()
            .is_err()
    );
    assert!(
        parse(&["play", "--list-devices=true"])
            .lists_playback_devices()
            .is_err()
    );
    for option in [
        "--playback=dsp",
        "--output-device=alsa:hw:0,0",
        "--normalize=off",
        "--bass=0",
        "--treble=0",
        "--seek=0",
        "--repeat=off",
        "--shuffle=off",
        "--seed=1",
        "--lyrics",
    ] {
        assert!(
            parse(&["play", "--list-devices", option])
                .lists_playback_devices()
                .is_err(),
            "{option}"
        );
    }
}

#[test]
fn a_valued_option_takes_the_next_word() {
    // `--album` used to be missing from the valued list: the title and the
    // album ended up glued together into one search string.
    let a = parse(&["track", "So What", "--album", "Kind of Blue"]);
    assert_eq!(a.positionals, ["So What"]);
    assert_eq!(a.value("album"), Some("Kind of Blue"));
}

#[test]
fn a_name_option_takes_the_whole_name() {
    // `artist Ozzy --with Jeff Beck` used to give --with the word "Jeff"
    // and leave "Beck" to be joined onto the artist, which turned the
    // question into one about an "Ozzy Beck" nobody had ever typed.
    let a = parse(&["artist", "Ozzy", "--with", "Jeff", "Beck"]);
    assert_eq!(a.positionals, ["Ozzy"]);
    assert_eq!(a.value("with"), Some("Jeff Beck"));
}

#[test]
fn a_name_ends_at_the_next_option() {
    let a = parse(&["artist", "Ozzy", "--with", "Zakk", "Wylde", "--json"]);
    assert_eq!(a.positionals, ["Ozzy"]);
    assert_eq!(a.value("with"), Some("Zakk Wylde"));
    assert!(a.has("json"));

    // Quoting still works, and gives the same thing.
    let quoted = parse(&["artist", "Ozzy", "--with", "Zakk Wylde"]);
    assert_eq!(quoted.value("with"), Some("Zakk Wylde"));
    assert_eq!(
        parse(&["artist", "Ozzy", "--with=Zakk Wylde"]).value("with"),
        Some("Zakk Wylde")
    );
}

#[test]
fn a_short_option_is_the_long_one_written_shorter() {
    // -o carries a value, which the old short-flag branch could not do: it
    // inserted a valueless flag and left the file name as a positional.
    for form in [
        vec!["albums", "-o", "out.csv"],
        vec!["albums", "-o=out.csv"],
        vec!["albums", "--output", "out.csv"],
        vec!["albums", "--output=out.csv"],
    ] {
        let a = parse(&form);
        assert_eq!(a.value("output"), Some("out.csv"), "form: {form:?}");
        assert!(a.positionals.is_empty(), "form: {form:?}");
    }
    // The valueless ones keep working.
    assert!(parse(&["-h"]).has("help"));
    assert!(parse(&["-v"]).has("version"));
    assert!(parse(&["-V"]).has("version"));
    assert!(parse(&["stats", "-j"]).has("json"));
}

#[test]
fn a_window_is_read_strictly() {
    let w = parse(&["albums", "--limit", "10", "--offset", "20"])
        .window(50)
        .expect("a window");
    assert_eq!(w.offset, 20);
    assert_eq!(w.limit, 10);
    assert_eq!(parse(&["albums"]).window(50).unwrap().limit, 50);
    assert_eq!(
        parse(&["albums", "--all"]).window(50).unwrap().limit,
        usize::MAX
    );

    // A limit that cannot be read used to fall back on the default and
    // answer a question nobody asked.
    assert!(parse(&["albums", "--limit", "abc"]).window(50).is_err());
    // Written with `=`, since a bare `-1` is refused earlier as a missing
    // value: an option's value may not start with a dash.
    assert!(parse(&["albums", "--offset=-1"]).window(50).is_err());
    assert!(
        parse(&["albums", "--offset", "-1"])
            .options_missing_a_value()
            .contains(&"offset"),
        "a value that looks like an option is not a value"
    );
    // Zero shows nothing, which nobody means.
    assert!(parse(&["albums", "--limit", "0"]).window(50).is_err());
    // And the two ways of saying how much are opposites.
    assert!(
        parse(&["albums", "--all", "--limit", "5"])
            .window(50)
            .is_err()
    );
}

#[test]
fn a_window_says_which_rows_it_shows() {
    let w = Window {
        offset: 50,
        limit: 50,
    };
    assert_eq!(w.shown(312), Some((51, 100)));
    // The last page is short, and stops at the last row rather than past it.
    assert_eq!(
        Window {
            offset: 300,
            limit: 50
        }
        .shown(312),
        Some((301, 312))
    );
    // Everything fits: the caller prints nothing.
    assert_eq!(
        Window {
            offset: 0,
            limit: 50
        }
        .shown(12),
        Some((1, 12))
    );
    // Past the end is not an error, but it has to be said.
    assert_eq!(
        Window {
            offset: 400,
            limit: 50
        }
        .shown(312),
        None
    );
    assert_eq!(
        Window {
            offset: 0,
            limit: usize::MAX
        }
        .shown(312),
        Some((1, 312))
    );
}

#[test]
fn a_word_option_keeps_taking_exactly_one_word() {
    // A number, a path or a keyword must not swallow what follows it: only
    // names are greedy, because only names have spaces in them.
    let a = parse(&["search", "--limit", "10", "coltrane"]);
    assert_eq!(a.value("limit"), Some("10"));
    assert_eq!(a.positionals, ["coltrane"]);

    let b = parse(&["albums", "--year", "1969", "--artist", "Miles", "Davis"]);
    assert_eq!(b.value("year"), Some("1969"));
    assert_eq!(b.value("artist"), Some("Miles Davis"));
}

#[test]
fn playback_options_keep_the_selection_and_parse_transport_settings() {
    let defaults = parse(&["play", "album"]).playback_options().unwrap();
    assert_eq!(defaults.seek_ms, 0);
    assert_eq!(defaults.repeat, aede_core::playback::Repeat::Off);
    assert_eq!(defaults.shuffle, PlaybackShuffle::Off);
    assert_eq!(defaults.seed, None);
    assert!(!defaults.lyrics);

    let args = parse(&[
        "play",
        "--seek",
        "1:02:03.125",
        "--repeat",
        "all",
        "--shuffle",
        "smart",
        "--seed",
        "18446744073709551615",
        "--lyrics",
        "album",
    ]);
    assert_eq!(args.positionals, ["album"]);
    let options = args.playback_options().unwrap();
    assert_eq!(options.seek_ms, 3_723_125);
    assert_eq!(options.repeat, aede_core::playback::Repeat::All);
    assert_eq!(options.shuffle, PlaybackShuffle::Smart);
    assert_eq!(options.seed, Some(u64::MAX));
    assert!(options.lyrics);

    for (time, milliseconds) in [
        ("0", 0),
        ("90", 90_000),
        ("1.5", 1_500),
        ("01:30", 90_000),
        ("90:00.001", 5_400_001),
        ("00:00:00.010", 10),
        ("18446744073709551.615", u64::MAX),
    ] {
        let args = parse(&["play", "album", &format!("--seek={time}")]);
        assert_eq!(args.playback_options().unwrap().seek_ms, milliseconds);
    }
    let random = parse(&[
        "play",
        "album",
        "--repeat=one",
        "--shuffle=random",
        "--seed=0",
    ])
    .playback_options()
    .unwrap();
    assert_eq!(random.repeat, aede_core::playback::Repeat::One);
    assert_eq!(random.shuffle, PlaybackShuffle::Random);
    assert_eq!(random.seed, Some(0));
}

#[test]
fn playback_options_refuse_missing_invalid_and_ineffective_values() {
    for option in ["seek", "repeat", "shuffle", "seed"] {
        let args = parse(&["play", "album", &format!("--{option}")]);
        assert_eq!(args.options_missing_a_value(), [option]);
        assert!(args.playback_options().is_err(), "--{option}");
    }
    for option in [
        "--repeat=queue",
        "--repeat=ALL",
        "--repeat=",
        "--shuffle=uniform",
        "--shuffle=SMART",
        "--shuffle=",
        "--lyrics=on",
        "--lyrics=",
    ] {
        assert!(
            parse(&["play", "album", option])
                .playback_options()
                .is_err(),
            "{option}"
        );
    }
    for seed in ["", "-1", "+1", "18446744073709551616", "1.5", " 1", "１"] {
        assert!(
            parse(&[
                "play",
                "album",
                "--shuffle=random",
                &format!("--seed={seed}")
            ])
            .playback_options()
            .is_err(),
            "{seed:?}"
        );
    }
    assert!(
        parse(&["play", "album", "--seed=0"])
            .playback_options()
            .is_err()
    );
    assert!(
        parse(&["play", "album", "--shuffle=off", "--seed=1"])
            .playback_options()
            .is_err()
    );
    for time in [
        "",
        "-1",
        "+1",
        "NaN",
        "inf",
        "1e3",
        ".5",
        "1.",
        "1.0001",
        " 1",
        "1 ",
        "1:60",
        "1:60:00",
        ":01",
        "1:",
        "1::01",
        "1:2:3:4",
        "1.5:02",
        "９０",
        "18446744073709552",
        "18446744073709551.616",
        "18446744073709551615:00:00",
    ] {
        assert!(
            parse(&["play", "album", &format!("--seek={time}")])
                .playback_options()
                .is_err(),
            "{time:?}"
        );
    }
}

#[test]
fn an_option_left_without_a_value_is_reported() {
    let a = parse(&["track", "So What", "--album"]);
    assert_eq!(a.options_missing_a_value(), ["album"]);
    // A flag that expects nothing is not concerned.
    let b = parse(&["stats", "--json"]);
    assert!(b.options_missing_a_value().is_empty());

    for command in ["import", "sources", "review", "relations"] {
        for value in ["", " ", "\t"] {
            let args = parse(&[command, &format!("--source={value}")]);
            assert_eq!(args.options_missing_a_value(), ["source"]);
        }
    }
    for source in ["musicbrainz", "Custom Provider", " Custom Provider "] {
        let args = parse(&["review", &format!("--source={source}")]);
        assert!(args.options_missing_a_value().is_empty());
        assert_eq!(args.value("source"), Some(source));
    }
    let cleared = parse(&["relation", "relationship-id", "--text="]);
    assert!(cleared.options_missing_a_value().is_empty());
    assert_eq!(cleared.value("text"), Some(""));
}

#[test]
fn command_and_positionals() {
    let a = parse(&["scan", "/music", "/other"]);
    assert_eq!(a.command, "scan");
    assert_eq!(a.positionals, ["/music", "/other"]);
}

#[test]
fn options_with_equals_and_separate() {
    let a = parse(&["albums", "--limit=5", "--artist", "Miles Davis"]);
    assert_eq!(a.value("limit"), Some("5"));
    assert_eq!(a.value("artist"), Some("Miles Davis"));
    assert_eq!(a.number_or("limit", 20), Ok(5));
}

#[test]
fn flags_without_value() {
    let a = parse(&["stats", "--json", "--no-color"]);
    assert!(a.has("json"));
    assert!(a.has("no-color"));
    assert_eq!(a.value("json"), None);
}

#[test]
fn double_dash_stops_options() {
    let a = parse(&["scan", "--", "--odd-folder"]);
    assert_eq!(a.positionals, ["--odd-folder"]);
}

#[test]
fn short_options() {
    let a = parse(&["-h"]);
    assert!(a.has("help"));
}

#[test]
fn unknown_options_are_named_as_they_were_typed() {
    let a = parse(&["stats", "--limite=3"]);
    assert_eq!(a.unknown_flags(&["limit", "json"]), ["--limite"]);

    // `-o` and `--output` are one option, and a message naming the long
    // form when the short one was typed sends the reader hunting for
    // something they never wrote. The same rule as the role names.
    let a = parse(&["artists", "-z"]);
    assert_eq!(a.unknown_flags(&["limit", "json"]), ["-z"]);
    let a = parse(&["artists", "-o", "out.csv"]);
    assert!(a.unknown_flags(&["output"]).is_empty(), "-o is --output");
}

#[test]
fn two_output_formats_together_are_refused_and_named() {
    let a = parse(&["album", "Scream", "--m3u", "--csv"]);
    assert_eq!(
        a.output_conflict(&["m3u", "csv", "json"]).as_deref(),
        Some("--m3u and --csv ask for different outputs. Pick one.")
    );
    // One format, or none, is not a conflict.
    let a = parse(&["album", "Scream", "--csv"]);
    assert_eq!(a.output_conflict(&["m3u", "csv", "json"]), None);
    let a = parse(&["album", "Scream"]);
    assert_eq!(a.output_conflict(&["m3u", "csv", "json"]), None);
    // A caller that only offers two of the three formats is not told about
    // the third: `stats` never grows a phantom `--m3u` conflict.
    let a = parse(&["stats", "--csv", "--m3u"]);
    assert_eq!(a.output_conflict(&["csv", "json"]), None);
}

#[test]
fn all_three_output_formats_are_named_together() {
    let a = parse(&["album", "Scream", "--m3u", "--csv", "--json"]);
    assert_eq!(
        a.output_conflict(&["m3u", "csv", "json"]).as_deref(),
        Some("--m3u, --csv and --json ask for different outputs. Pick one.")
    );
}

#[test]
fn a_dropped_letter_gets_a_suggestion_and_a_distant_word_does_not() {
    let known = &["limit", "label", "json", "all", "compilations"];
    assert_eq!(nearest("--limite", known).as_deref(), Some("--limit"));
    assert_eq!(nearest("--lmit", known).as_deref(), Some("--limit"));
    assert_eq!(
        nearest("--compilation", known).as_deref(),
        Some("--compilations")
    );
    // Two real options one letter apart from each other must not be
    // proposed for something that is neither.
    assert_eq!(nearest("--fegioregj", known), None);
    assert_eq!(nearest("--x", known), None);
}

#[test]
fn a_lone_dash_is_a_value_and_not_an_option() {
    // `--file -` is how everyone spells "read it from the pipe", and a
    // parser that reads the dash as an option refuses the one form the
    // user already knows.
    let a = parse(&["note", "--file", "-"]);
    assert_eq!(a.value("file"), Some("-"));
    // A dash followed by anything else is still an option.
    let a = parse(&["albums", "--limit", "-5"]);
    assert_eq!(a.value("limit"), None);
}

#[test]
fn an_option_does_not_eat_the_next_command() {
    // `--json` expects no value: `stats` must stay positional.
    let a = parse(&["--json", "stats"]);
    assert_eq!(a.command, "stats");
    assert!(a.has("json"));
}
#[test]
fn tone_options_accept_separate_negative_values() {
    let args = super::Args::parse([
        "play".into(),
        "song.flac".into(),
        "--bass".into(),
        "-6".into(),
        "--treble=3".into(),
    ]);
    assert_eq!(args.value("bass"), Some("-6"));
    assert_eq!(args.value("treble"), Some("3"));
    assert_eq!(args.positionals, ["song.flac"]);
}

#[test]
fn alac_order_assumption_is_an_explicit_valueless_pcm_playback_option() {
    assert!(!parse(&["play", "album"]).assume_alac_layout().unwrap());
    assert!(
        parse(&["play", "album", "--assume-alac-layout"])
            .assume_alac_layout()
            .unwrap()
    );
    for words in [
        vec!["play", "album", "--assume-alac-layout=true"],
        vec!["play", "album", "--assume-alac-layout", "--dsd-output=dop"],
        vec![
            "play",
            "album",
            "--assume-alac-layout",
            "--playback=bit-perfect",
        ],
    ] {
        assert!(parse(&words).assume_alac_layout().is_err());
    }
    assert!(
        parse(&["play", "--list-devices", "--assume-alac-layout"])
            .lists_playback_devices()
            .is_err()
    );
}

#[test]
fn pcm_ramp_cli_defaults_to_five_and_accepts_only_bounded_explicit_pcm_values() {
    assert_eq!(parse(&["play", "album"]).ramp_ms().unwrap(), None);
    for (value, expected) in [("0", 0), ("5", 5), ("100", 100)] {
        assert_eq!(
            parse(&["play", "album", "--ramp-ms", value])
                .ramp_ms()
                .unwrap(),
            Some(expected)
        );
    }
    for value in ["101", "-1", "1.5", "nan", ""] {
        assert!(
            parse(&["play", "album", "--ramp-ms", value])
                .ramp_ms()
                .is_err()
        );
    }
    assert!(parse(&["play", "album", "--ramp-ms"]).ramp_ms().is_err());
    for extra in [["--dsd-output", "dop"], ["--playback", "bit-perfect"]] {
        assert!(
            parse(&["play", "album", "--ramp-ms", "5", extra[0], extra[1]])
                .ramp_ms()
                .is_err()
        );
    }
    assert!(
        parse(&["play", "--list-devices", "--ramp-ms", "5"])
            .lists_playback_devices()
            .is_err()
    );
}

#[test]
fn dsd_pcm_clock_is_explicit_bounded_and_conflicts_with_original_bit_output() {
    assert_eq!(
        parse(&["play", "album"]).dsd_pcm_rate().unwrap().hz(),
        88200
    );
    for rate in ["88200", "176400", "352800"] {
        for command in ["play", "copy"] {
            assert_eq!(
                parse(&[command, "album", "--dsd-pcm-rate", rate])
                    .dsd_pcm_rate()
                    .unwrap()
                    .hz()
                    .to_string(),
                rate
            );
        }
    }
    for rate in ["0", "44100", "192000", "88200.0", "foo", ""] {
        assert!(
            parse(&["play", "album", "--dsd-pcm-rate", rate])
                .dsd_pcm_rate()
                .is_err()
        );
    }
    assert!(
        parse(&["play", "album", "--dsd-pcm-rate"])
            .dsd_pcm_rate()
            .is_err()
    );
    for (name, value) in [("--dsd-output", "dop"), ("--playback", "bit-perfect")] {
        assert!(
            parse(&["play", "album", name, value, "--dsd-pcm-rate", "88200"])
                .dsd_pcm_rate()
                .is_err()
        );
    }
}

#[test]
fn portable_profiles_select_dsp_and_refuse_conflicting_or_original_bit_routes() {
    let args = parse(&["play", "--dsp-profile", "settings.json", "album"]);
    assert_eq!(args.playback_policy().unwrap(), PlaybackPolicy::Dsp);
    for extra in [
        vec!["--playback", "without-effects"],
        vec!["--normalize", "off"],
        vec!["--bass", "0"],
        vec!["--treble", "0"],
    ] {
        let mut items = vec!["play", "--dsp-profile", "settings.json", "album"];
        items.extend(extra);
        assert!(parse(&items).playback_policy().is_err());
    }
    assert!(
        parse(&[
            "play",
            "--dsp-profile",
            "settings.json",
            "--dsd-output",
            "dop",
            "--output-device",
            "coreaudio:test",
            "album"
        ])
        .dsd_output()
        .is_err()
    );
    assert!(
        parse(&["play", "--dsp-profile", "settings.json", "--list-devices"])
            .lists_playback_devices()
            .is_err()
    );
}
