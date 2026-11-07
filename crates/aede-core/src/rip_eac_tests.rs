use super::*;
#[test]
fn current_evidence_expires_when_any_album_file_changes_and_exclusions_do_not_remove_files() {
    let dir = std::env::temp_dir().join(format!("aede-eac-{}", crate::clock::now_nanoseconds()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("track.wav");
    fs::write(&file, b"unrelated bytes").unwrap();
    let source = Source {
        reference: "release:fictional".into(),
        folders: [dir.clone()].into(),
        files: vec![("track:fictional".into(), file.clone(), false)],
        roots: vec![dir.to_str().unwrap().into()],
        excluded: vec![],
    };
    fs::write(dir.join("application.log"), vec![b'x'; 2 * 1024 * 1024]).unwrap();
    assert!(source.inspect(&dir).unwrap().logs.is_empty());
    fs::write(dir.join("rip.log"),"Exact Audio Copy V1.8\nTrack 1\n Filename missing.wav\n Copy CRC 12345678\n Copy OK\nNo errors occurred\nEnd of status report\n").unwrap();
    assert!(
        source
            .verify(&dir, &|| false, &mut |_, _| {})
            .unwrap()
            .current
    );
    assert!(source.inspect(&dir).unwrap().current);
    fs::write(file, b"changed").unwrap();
    assert!(!source.inspect(&dir).unwrap().current);
    assert!(source.verify(&dir, &|| true, &mut |_, _| {}).is_err());
    fs::write(dir.join("bad.log"), b"Exact Audio Copy V1.8\n\0binary").unwrap();
    let report = source.inspect(&dir).unwrap();
    assert!(report.logs.iter().any(|e| e.error.is_some()));
    assert!(source.verify(&dir, &|| false, &mut |_, _| {}).is_err());
    fs::remove_dir_all(dir).unwrap();
}
