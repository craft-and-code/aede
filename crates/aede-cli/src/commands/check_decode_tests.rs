use super::*;

fn verify(path: &Path, flac: bool) -> Result<Verification, String> {
    let properties = aede_core::tags::AudioProperties {
        codec: if flac { "flac".into() } else { String::new() },
        ..Default::default()
    };
    verify_source(path, |path, _| decode_file(path, &properties))
}

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../aede-core/tests/fixtures/track.flac")
}
struct Source(PathBuf);
impl Drop for Source {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
fn source(bytes: &[u8]) -> Source {
    source_with_extension(bytes, "flac")
}
fn source_with_extension(bytes: &[u8], extension: &str) -> Source {
    use std::io::Write;
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "aede-analysis-integrity-{}-{}.{extension}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .unwrap()
        .write_all(bytes)
        .unwrap();
    Source(path)
}
#[test]
fn analysis_core_full_decode_verifies_without_modifying_audio() {
    let path = fixture();
    let before = std::fs::read(&path).unwrap();
    let result = verify(&path, true).unwrap();
    assert_eq!(result.method, "FlacCompagnon · Rust · FLAC MD5 verified");
    assert!(result.hash);
    assert_eq!(std::fs::read(path).unwrap(), before);
}
#[test]
fn malformed_sources_and_directories_never_get_a_complete_verdict() {
    assert!(verify(Path::new(env!("CARGO_MANIFEST_DIR")), true).is_err());
    assert!(verify(Path::new(file!()), true).is_err());
}
#[test]
fn an_analysis_md5_mismatch_never_retries_with_another_decoder() {
    let mut bytes = std::fs::read(fixture()).unwrap();
    bytes[26] ^= 1;
    let path = source(&bytes);
    let error = verify(&path.0, true).err().unwrap();
    assert!(error.contains("MD5"), "{error}");
    assert_eq!(std::fs::read(&path.0).unwrap(), bytes);
}
#[test]
fn successful_complete_decode_without_a_reference_md5_is_not_a_verified_hash() {
    let mut bytes = std::fs::read(fixture()).unwrap();
    bytes[26..42].fill(0);
    let path = source(&bytes);
    let result = verify(&path.0, true).unwrap();
    assert!(!result.hash);
    assert!(result.method.contains("no FLAC MD5"));
    bytes.truncate(bytes.len() - 10);
    std::fs::write(&path.0, &bytes).unwrap();
    assert!(verify(&path.0, true).is_err());
}
#[test]
fn a_truncated_audio_tail_is_a_failure_and_never_rewrites_the_source() {
    let mut bytes = std::fs::read(fixture()).unwrap();
    bytes.truncate(bytes.len() - 10);
    let path = source(&bytes);
    assert!(verify(&path.0, true).is_err());
    assert_eq!(std::fs::read(&path.0).unwrap(), bytes);
}
#[test]
fn non_flac_decoding_does_not_invent_a_reference_md5() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../aede-core/tests/fixtures");
    let result = verify(&root.join("track.wav"), false).unwrap();
    assert!(!result.hash);
}

#[test]
fn matroska_flac_can_complete_a_decode_without_an_md5_verdict() {
    let bytes = include_bytes!("../../../aede-audio/tests/fixtures/format-parity/stereo-flac.mka");
    let source = source_with_extension(bytes, "mka");
    let tags = aede_core::tags::read(&source.0).unwrap();
    assert_eq!(tags.properties.codec, "flac");
    assert_eq!(tags.properties.container, "matroska");

    let result = verify_source(&source.0, |path, _| decode_file(path, &tags.properties)).unwrap();
    assert!(!result.hash);
    assert_eq!(result.method, "Rust · decoded without MD5 verification");
    assert_eq!(std::fs::read(&source.0).unwrap(), bytes);
}

#[test]
fn a_wave_header_without_pcm_cannot_receive_a_successful_decode_verdict() {
    let bytes = b"RIFF\x24\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\0\0\0\0";
    let wav = source_with_extension(bytes, "wav");
    let error = verify(&wav.0, false).err().unwrap();
    assert_eq!(error, "source contains no decodable audio frames");
    assert_eq!(std::fs::read(&wav.0).unwrap().as_slice(), bytes);
}

#[test]
#[cfg(unix)]
fn replacing_the_decoded_file_with_the_same_length_and_mtime_invalidates_the_verdict() {
    let mut bytes = std::fs::read(fixture()).unwrap();
    let original = source(&bytes);
    bytes[0] ^= 1;
    let replacement = source(&bytes);
    let before = std::fs::metadata(&original.0).unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&replacement.0)
        .unwrap()
        .set_modified(before.modified().unwrap())
        .unwrap();

    let result = verify_source(&original.0, |path, _| {
        let verdict = analysis_flac(path)?;
        std::fs::rename(&replacement.0, path).unwrap();
        let after = std::fs::metadata(path).unwrap();
        assert_eq!(before.len(), after.len());
        assert_eq!(before.modified().unwrap(), after.modified().unwrap());
        Ok(verdict)
    });
    assert_eq!(
        result.err().as_deref(),
        Some("source changed during verification")
    );
}

#[test]
fn a_decode_error_preserves_its_reason_only_if_the_source_stayed_available() {
    let unchanged = source(b"corrupt");
    let reference = "decoded FLAC audio does not match its STREAMINFO MD5";
    let error = verify_source(&unchanged.0, |_, _| Err(reference.into()))
        .err()
        .unwrap();
    assert_eq!(error, reference);

    let removed = source(b"corrupt");
    let error = verify_source(&removed.0, |path, _| {
        std::fs::remove_file(path).unwrap();
        Err(reference.into())
    })
    .err()
    .unwrap();
    assert_eq!(error, "source changed during verification");
}

#[test]
fn structured_decode_results_preserve_distinct_verdicts_and_escape_exact_paths() {
    use aede_core::json::Json;
    let rows = [
        FileResult {
            path: "/fixture/quoted \"title\".flac",
            outcome: Ok(Verification {
                method: "Rust · FLAC MD5 verified",
                hash: true,
            }),
        },
        FileResult {
            path: "/fixture/no-hash.flac",
            outcome: Ok(Verification {
                method: "Rust · decoded, no FLAC MD5",
                hash: false,
            }),
        },
        FileResult {
            path: "/fixture/bad.flac",
            outcome: Err("digest mismatch".into()),
        },
    ];
    let report = structured(&rows);
    let decoded = aede_core::json::parse(&report.to_string_compact()).unwrap();
    assert_eq!(report, decoded);
    assert_eq!(decoded.get("version"), Some(&Json::Num(1.0)));
    let Json::Arr(files) = decoded.get("files").unwrap() else {
        panic!("file array expected")
    };
    assert_eq!(files[0].get("path"), Some(&Json::Str(rows[0].path.into())));
    for (file, status) in files.iter().zip(["ok", "no_hash", "ko"]) {
        assert_eq!(file.get("status"), Some(&Json::Str(status.into())));
    }
    assert_eq!(
        files[2].get("message"),
        Some(&Json::Str("digest mismatch".into()))
    );
}

#[test]
fn json_flushes_each_verified_file_before_starting_the_next_decode() {
    use std::cell::RefCell;
    use std::rc::Rc;
    struct Writer {
        data: Rc<RefCell<Vec<u8>>>,
        flushed: Rc<RefCell<usize>>,
    }
    impl std::io::Write for Writer {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.data.borrow_mut().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            *self.flushed.borrow_mut() = self.data.borrow().len();
            Ok(())
        }
    }
    let data = Rc::new(RefCell::new(Vec::new()));
    let flushed = Rc::new(RefCell::new(0));
    let mut writer = Writer {
        data: data.clone(),
        flushed: flushed.clone(),
    };
    let rows = ["/first.flac", "/second.flac"]
        .into_iter()
        .enumerate()
        .map(|(index, path)| {
            if index == 1 {
                assert!(*flushed.borrow() > 0);
                let text = String::from_utf8(data.borrow().clone()).unwrap();
                assert!(text.contains("/first.flac"));
                assert!(!text.contains("/second.flac"));
            }
            FileResult {
                path,
                outcome: Ok(Verification {
                    method: "Rust",
                    hash: true,
                }),
            }
        });
    assert_eq!(write_json(&mut writer, rows).unwrap(), 0);
    let parsed =
        aede_core::json::parse(&String::from_utf8(data.borrow().clone()).unwrap()).unwrap();
    assert_eq!(
        parsed
            .get("version")
            .and_then(aede_core::json::Json::as_u64),
        Some(1)
    );
    assert_eq!(parsed.get("files").unwrap().as_arr().unwrap().len(), 2);
}

#[test]
fn shared_analysis_core_verifies_native_flac_at_every_supported_integer_precision() {
    let root =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../aede-core/tests/playback_fixtures/flac");
    for name in [
        "playback-stereo.flac",
        "playback-real24.flac",
        "playback32-mono.flac",
        "playback32-stereo.flac",
        "playback32-mid-side.flac",
        "playback-ogg-flac.oga",
    ] {
        let result = verify(&root.join(name), true).unwrap();
        assert!(result.hash, "{name}");
        assert!(result.method.contains("FlacCompagnon"));
    }
}
