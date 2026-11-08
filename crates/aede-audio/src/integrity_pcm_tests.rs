use super::*;
#[test]
fn source_identity_ignores_container_metadata_but_not_samples_and_refuses_partial_work() {
    let dir = std::env::temp_dir().join(format!(
        "pcm-identity-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("source.wav");
    let mut wav = b"RIFF".to_vec();
    wav.extend(44u32.to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(2u16.to_le_bytes());
    wav.extend(44100u32.to_le_bytes());
    wav.extend(176400u32.to_le_bytes());
    wav.extend(4u16.to_le_bytes());
    wav.extend(16u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(8u32.to_le_bytes());
    for sample in [1i16, -2, 32767, -32768] {
        wav.extend(sample.to_le_bytes());
    }
    std::fs::write(&path, &wav).unwrap();
    let original = inspect(&path, &|| false).unwrap();
    assert_eq!(original.frames, 2);
    // Independent SHA-256 vector over [1,-2,32767,-32768] represented as signed i32 LE.
    let expected = ring::digest::digest(
        &ring::digest::SHA256,
        &[1i32, -2, 32767, -32768]
            .into_iter()
            .flat_map(i32::to_le_bytes)
            .collect::<Vec<_>>(),
    );
    assert_eq!(original.sha256, crate::integrity::hex(expected.as_ref()));
    wav.extend(b"JUNK");
    wav.extend(4u32.to_le_bytes());
    wav.extend(b"meta");
    let size = (wav.len() - 8) as u32;
    wav[4..8].copy_from_slice(&size.to_le_bytes());
    std::fs::write(&path, &wav).unwrap();
    assert_eq!(inspect(&path, &|| false).unwrap().sha256, original.sha256);
    wav[44] = 2;
    std::fs::write(&path, &wav).unwrap();
    assert_ne!(inspect(&path, &|| false).unwrap().sha256, original.sha256);
    assert_eq!(inspect(&path, &|| true).unwrap_err(), Error::Cancelled);
    std::fs::remove_dir_all(dir).unwrap();
}
