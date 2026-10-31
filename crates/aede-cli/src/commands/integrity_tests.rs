use super::*;
#[test]
fn explicit_audit_accepts_one_file_and_refuses_wrong_or_malformed_baselines() {
    let file = std::env::temp_dir().join(format!("aede-cli-integrity-{}", std::process::id()));
    std::fs::write(&file, b"abc").unwrap();
    let path = file.to_string_lossy().to_string();
    for tail in [
        vec![],
        vec!["ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".to_string()],
    ] {
        let args = Args::parse(
            [
                vec!["integrity".to_string(), path.clone()],
                tail,
                vec!["--json".to_string()],
            ]
            .concat(),
        );
        integrity(&args).unwrap();
    }
    for tail in [
        vec!["0".repeat(64)],
        vec!["bad".into()],
        vec!["0".repeat(64), "extra".into()],
    ] {
        let args = Args::parse([vec!["integrity".to_string(), path.clone()], tail].concat());
        assert!(integrity(&args).is_err());
    }
    assert!(integrity(&Args::parse(["integrity".to_string()])).is_err());
    assert_eq!(std::fs::read(&file).unwrap(), b"abc");
    std::fs::remove_file(file).unwrap();
}
