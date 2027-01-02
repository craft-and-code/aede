use super::super::tests::{Film, Plan, element, read};
use super::*;
use crate::decode::{PcmStreamDecoder, film_chapters};

/// Forty frames of 32 ms.
const TOTAL: u64 = 40 * 1_536;

fn atom(ms: u64, title: Option<&str>, extra: &[u8]) -> Vec<u8> {
    let mut body = element(0x91, &(ms * 1_000_000).to_be_bytes());
    if let Some(title) = title {
        body.extend(element(0x80, &element(0x85, title.as_bytes())));
    }
    body.extend(extra);
    element(ATOM, &body)
}
fn listed(atoms: &[Vec<u8>], flags: &[u8]) -> Vec<u8> {
    let body = [flags.to_vec(), atoms.concat()].concat();
    element(CHAPTERS, &element(EDITION, &body))
}
fn before(chapters: Vec<u8>) -> Film {
    Plan {
        before: chapters,
        ..Plan::default()
    }
    .write()
}
fn found(film: &Film) -> Vec<(u64, u64, Option<String>)> {
    let film = film_chapters(&film.0).unwrap().unwrap();
    assert_eq!(film.sample_rate, 48_000);
    let rows = film.chapters.into_iter();
    rows.map(|row| (row.start, row.end, row.title)).collect()
}

/// Short films would lose their last chapter to the closing-mark rule, so marks sit early.
fn long() -> Plan {
    Plan {
        clusters: 40,
        picture: 40,
        ..Plan::default()
    }
}

#[test]
fn chapters_are_contiguous_and_cover_the_film() {
    let film = Plan {
        before: listed(
            &[
                atom(80, Some("First Song"), &[]),
                // A gap declared between two chapters is still played, with the first of them.
                atom(3_000, Some("  Second Song "), &element(0x92, &[1])),
                atom(6_400, None, &[]),
            ],
            &[],
        ),
        ..long()
    }
    .write();
    assert_eq!(
        found(&film),
        [
            (0, 144_000, Some("First Song".into())),
            (144_000, 307_200, Some("Second Song".into())),
            (307_200, 10 * TOTAL, None),
        ]
    );
}

#[test]
fn chapters_after_the_picture_are_found_through_the_index() {
    let film = Plan {
        after: listed(&[atom(0, Some("Only"), &[])], &[]),
        ..Plan::default()
    }
    .write();
    assert_eq!(found(&film), [(0, TOTAL, Some("Only".into()))]);
}

#[test]
fn hidden_disabled_late_and_closing_marks_are_not_tracks() {
    let film = Plan {
        before: listed(
            &[
                atom(0, Some("Song"), &[]),
                atom(2_000, Some("Hidden"), &element(0x98, &[1])),
                atom(3_000, Some("Disabled"), &element(0x4598, &[0])),
                atom(12_500, Some("Closing mark"), &[]),
                atom(99_000, Some("After the end"), &[]),
            ],
            &[],
        ),
        ..long()
    }
    .write();
    assert_eq!(found(&film), [(0, 10 * TOTAL, Some("Song".into()))]);
}

#[test]
fn the_default_edition_wins_and_an_ordered_one_is_refused() {
    let edition = |title, flags: &[u8]| {
        element(
            EDITION,
            &[flags.to_vec(), atom(0, Some(title), &[])].concat(),
        )
    };
    let both = [
        edition("Other", &[]),
        edition("Default", &element(0x45db, &[1])),
    ];
    let film = before(element(CHAPTERS, &both.concat()));
    assert_eq!(found(&film)[0].2.as_deref(), Some("Default"));
    let ordered = listed(&[atom(0, None, &[])], &element(0x45dd, &[1]));
    let error = film_chapters(&before(ordered).0).unwrap_err();
    assert!(error.to_string().contains("ordered"), "{error}");
}

#[test]
fn a_film_without_chapters_has_none_and_damage_is_an_error() {
    assert!(found(&Plan::default().write()).is_empty());
    let mut damaged = listed(&[atom(0, Some("Song"), &[])], &[]);
    let at = damaged.len() - 12;
    damaged[at] = 0xff;
    assert!(film_chapters(&before(damaged).0).is_err());
}

#[test]
fn intervals_joined_after_exact_seeks_equal_the_whole_film() {
    let film = Plan {
        before: listed(
            &[
                atom(0, None, &[]),
                atom(1_001, None, &[]),
                atom(4_567, None, &[]),
            ],
            &[],
        ),
        ..long()
    }
    .write();
    let whole = read(&mut PcmStreamDecoder::open(&film.0).unwrap()).unwrap();
    let mut joined: Vec<f64> = Vec::new();
    for (start, end, _) in found(&film) {
        let mut decoder = PcmStreamDecoder::open(&film.0).unwrap();
        let reached = decoder.seek_ac3(start).unwrap().unwrap_or(0);
        let rest = read(&mut decoder).unwrap();
        joined.extend(&rest[(start - reached) as usize * 2..(end - reached) as usize * 2]);
    }
    assert_eq!(joined.len(), whole.len());
    let first = joined.iter().zip(&whole).position(|(a, b)| a != b);
    assert_eq!(first, None, "samples differ at a chapter boundary");
}
