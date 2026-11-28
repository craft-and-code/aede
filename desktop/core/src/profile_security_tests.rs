use super::*;
#[test]
fn retained_technical_password_and_tls_key_are_not_plaintext_on_disk() {
    let fixture = Fixture::new();
    let _host = fixture.host();
    let mut config = read(&fixture.0).unwrap();
    config.identity = Some(configuration::Identity::generate().unwrap());
    config.pending_password = Some(configuration::random().unwrap());
    save(&fixture.0, &config).unwrap();
    let bytes = fs::read(fixture.0.join("server.json")).unwrap();
    assert!(serde_json::from_slice::<Value>(&bytes).is_err());
    for secret in [
        config.identity.as_ref().unwrap().password.as_bytes(),
        config.identity.as_ref().unwrap().private_key_pem.as_bytes(),
        config.pending_password.as_ref().unwrap().as_bytes(),
    ] {
        assert!(
            !bytes.windows(secret.len()).any(|window| window == secret),
            "a technical secret was persisted as plaintext"
        );
        let encoded = serde_json::to_vec(std::str::from_utf8(secret).unwrap()).unwrap();
        assert!(
            !bytes.windows(encoded.len()).any(|window| window == encoded),
            "a JSON-escaped secret was persisted in cleartext"
        );
    }
}

fn legacy_archive(fixture: &Fixture, config: &configuration::Configuration) -> std::path::PathBuf {
    let archives = fixture.0.join("archives");
    configuration::prepare_root(&archives).unwrap();
    let archive = archives.join("ab".repeat(32));
    configuration::prepare_root(&archive).unwrap();
    let path = archive.join("server.json");
    fs::write(&path, serde_json::to_vec(config).unwrap()).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    }
    archive
}
fn legacy_profile(fixture: &Fixture) -> configuration::Configuration {
    let _host = fixture.host();
    let mut config = read(&fixture.0).unwrap();
    config.identity = Some(configuration::Identity::generate().unwrap());
    config.pending_password = Some(configuration::random().unwrap());
    config.data_profile = Some("cd".repeat(32));
    fs::write(
        fixture.0.join("server.json"),
        serde_json::to_vec(&config).unwrap(),
    )
    .unwrap();
    config
}
#[test]
fn legacy_profiles_and_managed_archives_migrate_without_changing_identity_or_pending_renewal() {
    let fixture = Fixture::new();
    let config = legacy_profile(&fixture);
    let expected = serde_json::to_value(&config).unwrap();
    let archive = legacy_archive(&fixture, &config);
    let host = fixture.host();
    let root_bytes = fs::read(fixture.0.join("server.json")).unwrap();
    let archive_bytes = fs::read(archive.join("server.json")).unwrap();
    assert!(secret_storage::Codec::is_sealed(&root_bytes));
    assert!(secret_storage::Codec::is_sealed(&archive_bytes));
    assert_eq!(
        serde_json::to_value(read(&fixture.0).unwrap()).unwrap(),
        expected
    );
    assert_eq!(
        serde_json::to_value(read(&archive).unwrap()).unwrap(),
        expected
    );
    assert!(
        host.password().is_err(),
        "pending renewal must not reveal stale credentials"
    );
    assert!(!config.data_directory(&fixture.0).exists());
    drop(host);
    let _restarted = fixture.host();
    assert_eq!(fs::read(fixture.0.join("server.json")).unwrap(), root_bytes);
    assert_eq!(
        fs::read(archive.join("server.json")).unwrap(),
        archive_bytes
    );
}
struct Unavailable;
impl secret_storage::KeyStore for Unavailable {
    fn key(&self, _: bool) -> Result<[u8; 32], String> {
        Err("fictional locked vault".into())
    }
}
fn unavailable() -> std::sync::Arc<secret_storage::Codec> {
    std::sync::Arc::new(secret_storage::Codec::new(std::sync::Arc::new(Unavailable)))
}
#[test]
fn failed_migration_keeps_legacy_bytes_and_releases_profile_ownership_for_retry() {
    let fixture = Fixture::new();
    let config = legacy_profile(&fixture);
    let archive = legacy_archive(&fixture, &config);
    let before = fs::read(fixture.0.join("server.json")).unwrap();
    let archived = fs::read(archive.join("server.json")).unwrap();
    assert!(Host::with_secret_storage(fixture.0.clone(), PathBuf::new(), unavailable()).is_err());
    assert_eq!(fs::read(fixture.0.join("server.json")).unwrap(), before);
    assert_eq!(fs::read(archive.join("server.json")).unwrap(), archived);
    let _retry = fixture.host();
    assert!(secret_storage::Codec::is_sealed(
        &fs::read(fixture.0.join("server.json")).unwrap()
    ));
}
#[test]
fn locked_vault_or_changed_ciphertext_never_resets_or_rewrites_an_existing_profile() {
    let fixture = Fixture::new();
    drop(fixture.host());
    let path = fixture.0.join("server.json");
    let before = fs::read(&path).unwrap();
    assert!(Host::with_secret_storage(fixture.0.clone(), PathBuf::new(), unavailable()).is_err());
    assert_eq!(fs::read(&path).unwrap(), before);
    let mut changed = before;
    *changed.last_mut().unwrap() ^= 1;
    fs::write(&path, &changed).unwrap();
    assert!(crate::secret_test_support::host(fixture.0.clone(), PathBuf::new()).is_err());
    assert_eq!(fs::read(path).unwrap(), changed);
}
#[test]
fn an_encrypted_archive_prevents_replacement_key_creation_when_current_profile_is_missing() {
    struct OpeningOnly;
    impl secret_storage::KeyStore for OpeningOnly {
        fn key(&self, create: bool) -> Result<[u8; 32], String> {
            assert!(
                !create,
                "an archived key must not be replaced by a fresh default profile"
            );
            Err("fictional missing key".into())
        }
    }
    let fixture = Fixture::new();
    let config = legacy_profile(&fixture);
    let archive = legacy_archive(&fixture, &config);
    drop(fixture.host());
    let archived = fs::read(archive.join("server.json")).unwrap();
    fs::remove_file(fixture.0.join("server.json")).unwrap();
    let codec = std::sync::Arc::new(secret_storage::Codec::new(std::sync::Arc::new(OpeningOnly)));
    assert!(Host::with_secret_storage(fixture.0.clone(), PathBuf::new(), codec).is_err());
    assert!(!fixture.0.join("server.json").exists());
    assert_eq!(fs::read(archive.join("server.json")).unwrap(), archived);
}
#[cfg(unix)]
#[test]
fn a_managed_archive_symlink_is_refused_before_any_plaintext_profile_migration() {
    let fixture = Fixture::new();
    let _config = legacy_profile(&fixture);
    let before = fs::read(fixture.0.join("server.json")).unwrap();
    let archives = fixture.0.join("archives");
    configuration::prepare_root(&archives).unwrap();
    std::os::unix::fs::symlink(&fixture.0, archives.join("ef".repeat(32))).unwrap();
    assert!(crate::secret_test_support::host(fixture.0.clone(), PathBuf::new()).is_err());
    assert_eq!(fs::read(fixture.0.join("server.json")).unwrap(), before);
}

#[test]
fn an_old_interrupted_publication_keeps_its_partial_bytes_inside_an_encrypted_file() {
    for missing_current in [false, true] {
        let fixture = Fixture::new();
        drop(fixture.host());
        if missing_current {
            fs::remove_file(fixture.0.join("server.json")).unwrap();
        }
        let temporary = fixture.0.join(format!(".server-{}.tmp", "12".repeat(32)));
        let partial = b"{\"private_key_pem\":\"interrupted fictional private material";
        fs::write(&temporary, partial).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&temporary, fs::Permissions::from_mode(0o600)).unwrap();
        }
        let _host = fixture.host();
        let bytes = fs::read(&temporary).unwrap();
        assert!(
            secret_storage::Codec::is_sealed(&bytes),
            "an interrupted legacy write retained plaintext"
        );
        assert_eq!(
            crate::secret_test_support::codec()
                .open("server-profile", &bytes)
                .unwrap(),
            partial
        );
    }
}

#[test]
fn a_truncated_encrypted_staging_file_does_not_block_the_valid_published_profile() {
    let fixture = Fixture::new();
    drop(fixture.host());
    let original = fs::read(fixture.0.join("server.json")).unwrap();
    let temporary = fixture.0.join(format!(".server-{}.tmp", "34".repeat(32)));
    let truncated = &original[..secret_storage::OVERHEAD + 3];
    fs::write(&temporary, truncated).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&temporary, fs::Permissions::from_mode(0o600)).unwrap();
    }
    let _host = fixture.host();
    assert_eq!(fs::read(&temporary).unwrap(), truncated);
    assert_eq!(fs::read(fixture.0.join("server.json")).unwrap(), original);
}
