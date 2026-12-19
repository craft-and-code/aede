use super::{Error, Header, inspect_inner};
use std::io::{self, Cursor, Read, Seek, SeekFrom};

struct UnavailableAt<'a> {
    reader: Cursor<&'a [u8]>,
    offset: u64,
}

impl Read for UnavailableAt<'_> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        if self.reader.position() == self.offset {
            return Err(io::Error::from(io::ErrorKind::TimedOut));
        }
        self.reader.read(bytes)
    }
}

impl Seek for UnavailableAt<'_> {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.reader.seek(position)
    }
}

#[test]
fn metadata_probe_distinguishes_unavailable_headers_from_truncated_adts() {
    let id3 = b"ID3\x04\0\0\0\0\0\0";
    let aac = include_bytes!("../tests/fixtures/format-parity/surround-lc.aac");
    let first = Header::parse(aac[..7].try_into().unwrap()).unwrap();
    let second_frame = id3.len() + first.length;
    let mut source = id3.to_vec();
    source.extend_from_slice(aac);

    // Interrupt either the ID3 header or a later ADTS access unit.
    for offset in [4, second_frame as u64] {
        let mut reader = UnavailableAt {
            reader: Cursor::new(source.as_slice()),
            offset,
        };
        assert!(matches!(
            inspect_inner(&mut reader, source.len() as u64, None),
            Err(Error::IoError(error)) if error.kind() == io::ErrorKind::TimedOut
        ));
    }

    let truncated = &source[..second_frame + 3];
    assert!(matches!(
        inspect_inner(&mut Cursor::new(truncated), truncated.len() as u64, None),
        Err(Error::DecodeError(_))
    ));
}
