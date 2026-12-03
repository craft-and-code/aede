use super::*;

fn bootstrap(data: &Path, input: &str) -> Result<(Option<aede_server::DesktopTls>, bool), String> {
    super::bootstrap(data, input, None)
}

struct Data(std::path::PathBuf);
impl Data {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("aede-desktop-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}
impl Drop for Data {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
const INPUT: &str = r#"{"username":"desktop-test","password":"desktop-test-password-123"}"#;

#[test]
fn m2_strict_audit_desktop_bootstrap_preserves_independent_conclusions_after_reset() {
    use aede_core::conclusions::{self, Conclusions, FileConclusion};

    let mut retained = Vec::new();
    for sqlite in [false, true] {
        let data = Data::new(if sqlite { "reset-sqlite" } else { "reset-json" });
        bootstrap(&data.0, INPUT).unwrap();
        let accounts_before = std::fs::read(accounts::accounts_path(&data.0)).unwrap();
        let mut conclusions = Conclusions::default();
        conclusions
            .analyses
            .push(aede_core::analysis::FileAnalysis {
                path: "/temporarily-offline/analysed.flac".into(),
                source: "flaccompagnon".into(),
                source_version: 8,
                imported_at: 1_700_000_000,
                result_at_ns: 9_007_199_254_740_993,
                size_bytes: 42,
                modified_unix: 7,
                real_bit_depth: Some(24),
                source_data: Some(json::parse(r#"{"future_measurement":[1,2,3]}"#).unwrap()),
                ..Default::default()
            });
        conclusions.files.insert(
            "/temporarily-offline/fingerprinted.flac".into(),
            FileConclusion {
                size: 12,
                mtime: 9,
                mtime_subseconds: Some(17),
                integrity: None,
                fingerprint: Some(aede_core::fingerprint::Fingerprint {
                    data: "retained acoustic evidence".into(),
                    seconds: 123,
                }),
            },
        );
        let conclusions_path = conclusions::conclusions_path(&data.0);
        {
            let _guard = StoreLock::acquire(&data.0).unwrap();
            if sqlite {
                assert!(store::sqlite::migrate(&data.0).unwrap());
            }
            conclusions::save(&conclusions, &conclusions_path).unwrap();
            let args = crate::args::Args::parse([
                "reset".to_owned(),
                format!("--data={}", data.0.display()),
                "--yes".to_owned(),
            ]);
            crate::commands::reset::reset(&args).unwrap();
        }
        assert!(
            store::load(&store::catalog_path(&data.0))
                .unwrap()
                .is_none()
        );
        let before = std::fs::read(&conclusions_path).unwrap();
        let catalog_path = store::catalog_path(&data.0);
        let empty_catalog = std::fs::read(&catalog_path).ok();
        let unreadable = b"unreadable retained conclusions";
        std::fs::write(&conclusions_path, unreadable).unwrap();
        assert!(bootstrap(&data.0, INPUT).is_err(), "sqlite={sqlite}");
        assert_eq!(std::fs::read(&conclusions_path).unwrap(), unreadable);
        assert_eq!(std::fs::read(&catalog_path).ok(), empty_catalog);
        assert_eq!(
            std::fs::read(accounts::accounts_path(&data.0)).unwrap(),
            accounts_before
        );
        std::fs::write(&conclusions_path, &before).unwrap();

        bootstrap(&data.0, INPUT).unwrap();

        let recovered = store::load(&store::catalog_path(&data.0)).unwrap().unwrap();
        let after = conclusions::load(&conclusions_path).unwrap().unwrap();
        assert!(recovered.files.is_empty());
        assert!(store::sqlite::is_catalog(&store::catalog_path(&data.0)) == sqlite);
        assert_eq!(
            std::fs::read(accounts::accounts_path(&data.0)).unwrap(),
            accounts_before
        );
        assert_eq!(after.files.len(), 1, "sqlite={sqlite}");
        retained.push((
            sqlite,
            after.analyses == conclusions.analyses,
            recovered.analyses == conclusions.analyses,
            std::fs::read(&conclusions_path).unwrap() == before,
        ));
    }
    assert_eq!(
        retained,
        [(false, true, true, true), (true, true, true, true)]
    );
}

#[test]
fn bootstrap_retains_account_identity_and_catalog() {
    let data = Data::new("retained");
    assert!(bootstrap(&data.0, INPUT).unwrap().1);
    let before = std::fs::read(accounts::accounts_path(&data.0)).unwrap();
    bootstrap(&data.0, INPUT).unwrap();
    assert_eq!(
        before,
        std::fs::read(accounts::accounts_path(&data.0)).unwrap()
    );
    assert!(
        store::load(&store::catalog_path(&data.0))
            .unwrap()
            .is_some()
    );
    assert!(
        bootstrap(
            &data.0,
            r#"{"username":"other","password":"other-long-password-123"}"#
        )
        .is_err()
    );
    assert_eq!(
        before,
        std::fs::read(accounts::accounts_path(&data.0)).unwrap()
    );
}
#[test]
fn bootstrap_refuses_corruption_and_unknown_fields() {
    let data = Data::new("invalid");
    assert!(
        bootstrap(
            &data.0,
            r#"{"username":"x","password":"long-enough-password","extra":true}"#
        )
        .is_err()
    );
    assert!(!accounts::accounts_path(&data.0).exists());
    std::fs::write(store::catalog_path(&data.0), b"broken").unwrap();
    assert!(bootstrap(&data.0, INPUT).is_err());
    assert_eq!(
        std::fs::read(store::catalog_path(&data.0)).unwrap(),
        b"broken"
    );
    assert!(!accounts::accounts_path(&data.0).exists());
}

#[test]
fn desktop_tls_bootstrap_rejects_bad_identity_before_creating_stores() {
    let data = Data::new("bad-tls");
    let input = INPUT.trim_end_matches('}').to_owned()
        + r#","tls":{"certificate":"invalid","private_key":"invalid"}}"#;
    assert!(bootstrap(&data.0, &input).is_err());
    assert!(!accounts::accounts_path(&data.0).exists());
    assert!(!store::catalog_path(&data.0).exists());
}

#[test]
fn interactive_hosting_cannot_create_an_anonymous_or_plaintext_installation() {
    let data = Data::new("interactive-refusal");
    for request in [
        r#"{"interactive":true}"#,
        r#"{"interactive":false}"#,
        r#"{"interactive":true,"username":"operator","password":"a long test passphrase"}"#,
    ] {
        assert!(bootstrap(&data.0, request).is_err());
        assert!(!accounts::accounts_path(&data.0).exists());
        assert!(!store::catalog_path(&data.0).exists());
    }
}

#[test]
fn desktop_control_eof_only_drains_and_force_requires_an_exact_complete_command() {
    let mut commands = Vec::new();
    read_control(std::io::Cursor::new(b""), |force| commands.push(force)).unwrap();
    assert_eq!(commands, [false]);
    let mut commands = Vec::new();
    read_control(
        std::io::Cursor::new(
            b"{\"desktopCommand\":\"shutdown\"}\n{\"desktopCommand\":\"force-stop\"}\n",
        ),
        |force| commands.push(force),
    )
    .unwrap();
    assert_eq!(commands, [false, true, false]);
    for invalid in [
        b"{\"desktopCommand\":\"force-stop\"}".as_slice(),
        b"{\"desktopCommand\":\"force-stop\",\"pid\":1}\n".as_slice(),
        b"{\"desktopCommand\":\"kill\"}\n".as_slice(),
        &[b'x'; 129],
    ] {
        let mut commands = Vec::new();
        assert!(read_control(std::io::Cursor::new(invalid), |force| commands.push(force)).is_err());
        assert!(
            commands.is_empty(),
            "invalid control must never cancel work"
        );
    }
}
