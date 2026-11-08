use super::super::*;
pub(super) fn reference_fixture(label: &str) -> (PathBuf, Source, Vec<u8>) {
    let directory = std::env::temp_dir().join(format!(
        "aede-eac-reference-{label}-{}",
        crate::clock::now_nanoseconds()
    ));
    fs::create_dir_all(&directory).unwrap();
    let path = directory.join("track.wav");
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
    wav.extend([0u8; 8]);
    fs::write(&path, &wav).unwrap();
    fs::write(directory.join("rip.log"), "Exact Audio Copy V1.8\nNull samples used in CRC calculations : Yes\nTrack 1\n Filename track.wav\n Copy CRC 6522DF69\n Copy OK\nNo errors occurred\nEnd of status report\n").unwrap();
    let source = Source {
        reference: "release:fictional".into(),
        folders: [directory.clone()].into(),
        files: vec![("track:fictional".into(), path.clone(), false)],
        roots: vec![directory.to_str().unwrap().into()],
        excluded: vec![],
    };
    (directory, source, wav)
}
