use super::*;
use std::time::Duration;
#[test]
fn http_profile_accepts_only_exact_numeric_loopback_origins() {
    let local_endpoint =
        |origin: &str| Account::new("Aède", origin, std::env::temp_dir().join("unused")).ok();
    for value in ["http://127.0.0.1:8787", "http://[::1]:8787"] {
        assert!(local_endpoint(value).is_some());
    }
    for value in [
        "https://127.0.0.1",
        "http://localhost",
        "http://127.0.0.1/path",
        "http://user@127.0.0.1",
        "http://192.0.2.1",
        "http://127.0.0.1/?token=secret",
    ] {
        assert!(local_endpoint(value).is_none(), "{value}");
    }
}

#[cfg(unix)]
#[test]
fn http_profile_refuses_a_non_regular_session_file_without_waiting_for_a_writer() {
    let root = std::env::temp_dir().join(format!("aede-mcp-session-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("session.fifo");
    assert!(
        std::process::Command::new("mkfifo")
            .args(["-m", "600"])
            .arg(&path)
            .status()
            .unwrap()
            .success()
    );
    let aede = Account::new("Aède", "http://127.0.0.1:1", path.clone()).unwrap();
    let (send, receive) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        let error = aede_mcp_runtime::run(async {
            aede.session().await?;
            Ok(())
        })
        .err()
        .map(|e| e.to_string());
        send.send(error).unwrap()
    });
    let answer = receive.recv_timeout(Duration::from_secs(1));
    // Unblock the defective implementation so a failing test still cleans up.
    if answer.is_err() {
        drop(std::fs::OpenOptions::new().write(true).open(&path).unwrap());
    }
    worker.join().unwrap();
    std::fs::remove_dir_all(root).unwrap();
    assert_eq!(
        answer.unwrap(),
        Some("Invalid Aède session file".to_owned())
    );
}

#[tokio::test]
async fn artist_discovery_rejects_non_artist_selectors_before_session_access() {
    let client = Aede {
        account: Account::new(
            "Aède",
            "http://127.0.0.1:1",
            std::env::temp_dir().join("absent"),
        )
        .unwrap(),
    };
    for reference in ["artist: ", "track:one", "artist:bad\nname"] {
        assert!(
            client
                .artist_discovery(Parameters(ArtistDiscovery {
                    reference: reference.into()
                }))
                .await
                .is_err()
        );
    }
}
