use std::time::Instant;

use super::{Action, ESCAPE_BYTE_TIMEOUT, KeyParser};

#[test]
fn ordinary_playback_keys_work_after_an_escape_sequence_times_out() {
    let start = Instant::now();
    for prefix in [b"\x1b".as_slice(), b"\x1b[", b"\x1bO", b"\x1b[1;5"] {
        let mut parser = KeyParser::default();
        for &byte in prefix {
            assert_eq!(parser.feed(byte, start), None);
        }
        assert_eq!(
            parser.feed(b'q', start + ESCAPE_BYTE_TIMEOUT),
            Some(Action::Stop),
            "prefix {prefix:?}"
        );
    }
}

#[test]
fn the_escape_timeout_is_renewed_by_each_byte_of_an_arrow_sequence() {
    let mut parser = KeyParser::default();
    let start = Instant::now();
    let step = ESCAPE_BYTE_TIMEOUT / 2;
    for (index, &byte) in b"\x1b[1;5".iter().enumerate() {
        assert_eq!(parser.feed(byte, start + step * index as u32), None);
    }
    assert_eq!(parser.feed(b'C', start + step * 5), Some(Action::Next));
}

#[test]
fn interrupt_stops_playback_and_clears_an_incomplete_escape_sequence() {
    let now = Instant::now();
    for prefix in [b"\x1b".as_slice(), b"\x1b[", b"\x1bO", b"\x1b[1;5"] {
        let mut parser = KeyParser::default();
        for &byte in prefix {
            assert_eq!(parser.feed(byte, now), None);
        }
        assert_eq!(
            parser.feed(0x03, now),
            Some(Action::Stop),
            "prefix {prefix:?}"
        );
        assert_eq!(parser.feed(b'n', now), Some(Action::Next));
    }
}

#[test]
fn one_key_controls_playback_without_enter() {
    let now = Instant::now();
    let mut parser = KeyParser::default();
    let mut feed = |byte| parser.feed(byte, now);
    assert_eq!(feed(b' '), Some(Action::Pause));
    assert_eq!(feed(b'n'), Some(Action::Next));
    assert_eq!(feed(b'p'), Some(Action::Previous));
    assert_eq!(feed(b'q'), Some(Action::Stop));
    assert_eq!(feed(0x03), Some(Action::Stop));
    assert_eq!(feed(b'['), Some(Action::SeekRelative(-10_000)));
    assert_eq!(feed(b']'), Some(Action::SeekRelative(10_000)));
    assert_eq!(feed(b'r'), Some(Action::CycleRepeat));
    assert_eq!(feed(b'z'), Some(Action::CycleShuffle));
    assert_eq!(feed(b'x'), None);
}

#[test]
fn arrow_keys_select_adjacent_tracks() {
    let now = Instant::now();
    let mut parser = KeyParser::default();
    let mut feed = |byte| parser.feed(byte, now);
    assert_eq!(feed(0x1b), None);
    assert_eq!(feed(b'['), None);
    assert_eq!(feed(b'C'), Some(Action::Next));
    assert_eq!(feed(0x1b), None);
    assert_eq!(feed(b'['), None);
    assert_eq!(feed(b'D'), Some(Action::Previous));
    for byte in [0x1b, 0x1b, b'['] {
        assert_eq!(feed(byte), None);
    }
    assert_eq!(feed(b'D'), Some(Action::Previous));
}

#[test]
fn escape_sequences_do_not_trigger_plain_transport_keys() {
    let now = Instant::now();
    let mut parser = KeyParser::default();
    let mut feed = |byte| parser.feed(byte, now);
    for byte in [0x1b, b'[', b'1', b';', b'2', b'r'] {
        assert_eq!(feed(byte), None);
    }
    assert_eq!(feed(b'r'), Some(Action::CycleRepeat));
    for byte in [0x1b, b'[', b'1', b';', b'5'] {
        assert_eq!(feed(byte), None);
    }
    assert_eq!(feed(b'C'), Some(Action::Next));
    for byte in [0x1b, b'O'] {
        assert_eq!(feed(byte), None);
    }
    assert_eq!(feed(b'D'), Some(Action::Previous));
}
