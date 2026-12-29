use super::*;
use crate::playback::temporary_source::TemporarySource;
use std::os::unix::fs::PermissionsExt;

#[test]
fn a_fallback_decoder_error_after_pcm_is_not_reported_as_eof() {
    let input = TemporarySource::wav(b"fixture");
    let program = input.path().with_file_name("fake-ffmpeg");
    std::fs::write(
        &program,
        r#"#!/bin/sh
printf '\000\000\000\000\000\000\000\000'
printf 'audio decoding failed\n' >&2
for argument in "$@"; do
    if [ "$argument" = "-xerror" ]; then
        exit 1
    fi
done
exit 0
"#,
    )
    .unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();

    let mut stream =
        FfmpegStream::open_with_program(input.path(), 8_000, 1, program.to_str().unwrap()).unwrap();
    assert_eq!(stream.next_chunk().unwrap(), Some(vec![0.]));
    assert!(
        matches!(stream.next_chunk(), Err(Error::External(message)) if message.contains("audio decoding failed"))
    );
    for _ in 0..2 {
        assert!(
            matches!(stream.next_chunk(), Err(Error::External(_))),
            "a failed decoder must stay failed"
        );
    }
    assert_eq!(std::fs::read(input.path()).unwrap(), b"fixture");
}

#[test]
fn non_finite_fallback_pcm_retires_the_decoder_before_successful_eof() {
    let input = TemporarySource::wav(b"fixture");
    let program = input.path().with_file_name("fake-ffmpeg");
    std::fs::write(
        &program,
        r#"#!/bin/sh
printf '\000\000\000\000\000\000\360\177'
printf '\000\000\000\000\000\000\000\000'
"#,
    )
    .unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();

    let mut stream =
        FfmpegStream::open_with_program(input.path(), 8_000, 1, program.to_str().unwrap()).unwrap();
    assert!(matches!(stream.next_chunk(), Err(Error::NonFiniteSample)));
    assert!(matches!(stream.next_chunk(), Err(Error::External(_))));
}

#[test]
fn a_clean_fallback_end_remains_available_as_eof_on_later_reads() {
    let input = TemporarySource::wav(b"fixture");
    let program = input.path().with_file_name("fake-ffmpeg");
    std::fs::write(
        &program,
        "#!/bin/sh\nprintf '\\000\\000\\000\\000\\000\\000\\000\\000'\nexit 0\n",
    )
    .unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();

    let mut stream =
        FfmpegStream::open_with_program(input.path(), 8_000, 1, program.to_str().unwrap()).unwrap();
    assert_eq!(stream.next_chunk().unwrap(), Some(vec![0.]));
    assert!(stream.next_chunk().unwrap().is_none());
    assert!(stream.next_chunk().unwrap().is_none());
}
