use super::*;
use std::io::{BufReader, Cursor, ErrorKind};

#[test]
fn empty_line_skips_but_eof_quits_even_after_an_unterminated_answer() {
    let mut session = Session::default();
    let mut input = BufReader::with_capacity(2, "\r\np\r\naccept".as_bytes());
    assert_eq!(
        session.read_action(&mut input, None).unwrap(),
        Action::Moved
    );
    assert_eq!(session.index(), 1);
    assert_eq!(
        session.read_action(&mut input, None).unwrap(),
        Action::Moved
    );
    assert_eq!(session.index(), 0);
    assert_eq!(
        session.read_action(&mut input, None).unwrap(),
        Action::Save(Some(ReviewDecision::Accepted))
    );
    assert_eq!(session.read_action(&mut input, None).unwrap(), Action::Quit);
}

#[test]
fn too_long_or_non_utf8_input_never_moves_the_cursor() {
    let mut session = Session::default();
    let line = format!("r{}\n", " ".repeat(MAX_REPLY_BYTES - 2));
    assert_eq!(
        session.read_action(&mut line.as_bytes(), None).unwrap(),
        Action::Save(Some(ReviewDecision::Rejected))
    );
    let mut huge = Cursor::new(format!("s{}\na\n", " ".repeat(MAX_REPLY_BYTES * 4)));
    assert_eq!(
        session.read_action(&mut huge, None).unwrap_err().kind(),
        ErrorKind::InvalidData
    );
    assert_eq!(huge.position(), MAX_REPLY_BYTES as u64 + 1);
    assert_eq!(
        session.answer(&" ".repeat(MAX_REPLY_BYTES + 1), None),
        Action::Invalid
    );
    assert_eq!(
        session
            .read_action(&mut &b"a\xff\n"[..], None)
            .unwrap_err()
            .kind(),
        ErrorKind::InvalidData
    );
    assert_eq!(session.index(), 0);
    assert_eq!(session.summary(), &Summary::default());
}

#[test]
fn literal_preserves_printable_names_and_exposes_invisible_formatting() {
    assert_eq!(literal("漫画 العربية ﬂ"), "漫画 العربية ﬂ");
    for c in [
        '\u{1b}', '\t', '\n', '\r', '\u{061c}', '\u{200e}', '\u{200f}', '\u{2028}', '\u{2029}',
        '\u{202e}', '\u{2066}', '\u{2069}',
    ] {
        assert_eq!(literal(&c.to_string()), c.escape_default().to_string());
    }
}
