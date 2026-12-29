use super::*;
use aede_core::analysis::FileAnalysis;
use aede_core::audit::integrity::Verdict;
use aede_core::model::{AudioFile, IntegrityRecord, Track};

fn track(disc: Option<u32>, number: Option<u32>) -> Track {
    Track {
        disc_no: disc,
        track_no: number,
        ..Default::default()
    }
}

#[test]
fn a_single_disc_album_shows_a_plain_number() {
    // A column of "1-01, 1-02" on every album in a library is noise: the
    // disc is worth saying only where there is more than one.
    assert_eq!(track_number(&track(Some(1), Some(7)), 1), "7");
    assert_eq!(track_number(&track(None, Some(7)), 1), "7");
    assert_eq!(track_number(&track(None, None), 1), "—");
}

#[test]
fn a_later_disc_keeps_its_number_when_it_is_the_only_one_available() {
    assert_eq!(track_number(&track(Some(2), Some(7)), 1), "2-07");
}

#[test]
fn a_box_set_says_which_disc() {
    // Numbered 1, 2, 3, 1, 2, 3 with nothing saying which disc, the page
    // cannot be read against the object on the shelf.
    assert_eq!(track_number(&track(Some(2), Some(7)), 3), "2-07");
    // Zero-padded so the column lines up: "2-7" beside "2-11" reads as two
    // different widths of the same thing.
    assert_eq!(track_number(&track(Some(2), Some(11)), 3), "2-11");
    // A track whose disc the tags forgot belongs to the first, which is
    // where the model orders it.
    assert_eq!(track_number(&track(None, Some(3)), 2), "1-03");
    assert_eq!(track_number(&track(Some(2), None), 2), "—");
}

#[test]
fn what_was_verified_is_said_in_a_fraction_only_when_it_needs_one() {
    let reading = |seen, good, bad, stale| Reading {
        seen,
        good,
        bad,
        stale,
    };
    // The whole album, and nothing went wrong: no denominator, because
    // "12 of 12" on every page is a fraction nobody reads twice.
    assert_eq!(
        wording(&reading(12, 12, 0, 0), 12, "intact", "damaged"),
        "12 intact"
    );
    // Part of it, which is exactly the case the denominator exists for.
    assert_eq!(
        wording(&reading(9, 9, 0, 0), 12, "intact", "damaged"),
        "9 of 12 intact"
    );
    // A failure is never folded into the good count.
    assert_eq!(
        wording(&reading(12, 11, 1, 0), 12, "MD5 matches", "MD5 failed"),
        "11 MD5 matches, 1 MD5 failed"
    );
    // An answer about bytes that have changed since is neither good nor
    // bad — it is void, and says so.
    assert_eq!(
        wording(&reading(12, 10, 0, 2), 12, "MD5 matches", "MD5 failed"),
        "10 MD5 matches, 2 stale"
    );
    // A report that never opened the checksum has said nothing about
    // matching, and "0 of 12 MD5 matches" would read as twelve failures.
    assert_eq!(
        wording(&reading(12, 0, 0, 0), 12, "MD5 matches", "MD5 failed"),
        "12 analysed"
    );
    assert_eq!(
        wording(&reading(12, 3, 0, 0), 12, "MD5 matches", "MD5 failed"),
        "3 of 12 MD5 matches"
    );
    // And a count of zero is never printed: "0 MD5 matches, 1 failed" says
    // the same thing twice and buries the half that matters.
    assert_eq!(
        wording(&reading(1, 0, 1, 0), 1, "MD5 matches", "MD5 failed"),
        "1 MD5 failed"
    );
}

#[test]
fn album_verification_only_counts_explicit_md5_matches() {
    let path = "/music/album/song.flac";
    let mut catalog = Catalog {
        files: vec![AudioFile {
            path: path.into(),
            size: 100,
            mtime: 10,
            ..Default::default()
        }],
        tracks: vec![Track::default()],
        analyses: vec![FileAnalysis {
            path: path.into(),
            source: "flaccompagnon".into(),
            size_bytes: 100,
            modified_unix: 10,
            ..Default::default()
        }],
        ..Default::default()
    };
    let release = Release {
        track_ids: vec![0],
        ..Default::default()
    };
    for (state, expected) in [
        (None, "flaccompagnon: 1 analysed"),
        (Some("NoSignature"), "flaccompagnon: 1 analysed"),
        (Some("Present"), "flaccompagnon: 1 analysed"),
        (Some("Error"), "flaccompagnon: 1 analysed"),
        (Some("FutureState"), "flaccompagnon: 1 analysed"),
        (Some("Match"), "flaccompagnon: 1 MD5 matches"),
        (Some("Mismatch"), "flaccompagnon: 1 MD5 failed"),
    ] {
        catalog.analyses[0].md5_state = state.map(str::to_owned);
        assert_eq!(
            verification(&catalog, &release).as_deref(),
            Some(expected),
            "{state:?}"
        );
    }
}

#[test]
fn album_verification_counts_physical_files_once_for_shared_tracks() {
    let path = "/music/album/disc.iso";
    let catalog = Catalog {
        files: vec![
            AudioFile {
                path: path.into(),
                size: 200,
                mtime: 10,
                integrity: Some(IntegrityRecord {
                    verdict: Verdict::Intact,
                    method: "fixture".into(),
                    checked_at: 20,
                }),
                ..Default::default()
            },
            AudioFile {
                id: 1,
                path: "/music/album/extra.flac".into(),
                ..Default::default()
            },
        ],
        tracks: vec![
            Track::default(),
            Track {
                id: 1,
                file_id: 0,
                ..Default::default()
            },
            Track {
                id: 2,
                file_id: 1,
                ..Default::default()
            },
        ],
        analyses: vec![FileAnalysis {
            path: path.into(),
            source: "flaccompagnon".into(),
            size_bytes: 200,
            modified_unix: 10,
            dr_db: Some(8.5),
            ..Default::default()
        }],
        ..Default::default()
    };
    let release = Release {
        track_ids: vec![0, 1, 2],
        ..Default::default()
    };
    assert_eq!(
        verification(&catalog, &release).as_deref(),
        Some("checked: 1 of 2 intact · flaccompagnon: 1 analysed")
    );
}

#[test]
fn album_verification_selects_the_latest_current_analysis_per_file_and_source() {
    let path = "/music/album/song.flac";
    let latest = FileAnalysis {
        path: path.into(),
        source: "flaccompagnon".into(),
        size_bytes: 100,
        modified_unix: 10,
        result_at_ns: 20,
        imported_at: 21,
        md5_state: Some("Match".into()),
        ..Default::default()
    };
    let mut catalog = Catalog {
        files: vec![AudioFile {
            path: path.into(),
            size: 100,
            mtime: 10,
            ..Default::default()
        }],
        tracks: vec![Track::default()],
        analyses: vec![
            latest.clone(),
            FileAnalysis {
                result_at_ns: 5,
                imported_at: 25,
                md5_state: Some("Mismatch".into()),
                ..latest.clone()
            },
            FileAnalysis {
                result_at_ns: 30,
                modified_unix: 9,
                md5_state: Some("Mismatch".into()),
                ..latest.clone()
            },
            FileAnalysis {
                source: "other-tool".into(),
                md5_state: Some("Mismatch".into()),
                ..latest
            },
        ],
        ..Default::default()
    };
    let release = Release {
        track_ids: vec![0],
        ..Default::default()
    };
    let expected = Some("flaccompagnon: 1 MD5 matches · other-tool: 1 MD5 failed");
    assert_eq!(verification(&catalog, &release).as_deref(), expected);
    catalog.analyses.reverse();
    assert_eq!(verification(&catalog, &release).as_deref(), expected);
}

#[test]
fn the_summary_counts_the_discs_of_a_box_set_and_only_of_a_box_set() {
    // 4 discs is the answer to "is my rip complete?", and counting the
    // "4-xx" rows by hand to get it is work the page should have done.
    assert_eq!(
        summary(4, 85, 16_451_000, 1_500_000_000),
        "4 discs · 85 tracks · 4:34:11 · 1.5 GB"
    );
    // On a single disc the word carries nothing, and a line that always
    // reads the same stops being read at all.
    assert_eq!(
        summary(1, 9, 2_700_000, 300_000_000),
        "9 tracks · 45:00 · 300.0 MB"
    );
}
