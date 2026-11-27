use super::*;
use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::sync::atomic::{AtomicU64, Ordering};
struct Fixture {
    root: PathBuf,
    player: Player,
}
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "aede-mcp-player-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        fs::create_dir_all(&root).unwrap();
        let player = Player {
            file: root.join("player.json"),
            data: root.clone(),
        };
        Self { root, player }
    }
    fn descriptor(&self, address: &str, data: &std::path::Path) {
        fs::write(
            &self.player.file,
            json!({"version":1,"token":"a".repeat(64),"address":address,"catalogue":data})
                .to_string(),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&self.player.file, fs::Permissions::from_mode(0o600)).unwrap();
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}
#[test]
fn player_commands_reach_only_the_private_matching_application_and_return_its_acknowledgement() {
    let fixture = Fixture::new();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    fixture.descriptor(&listener.local_addr().unwrap().to_string(), &fixture.root);
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let mut line = String::new();
        BufReader::new(&socket).read_line(&mut line).unwrap();
        let envelope: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(envelope["token"], "a".repeat(64));
        assert_eq!(envelope["request"]["action"], "play");
        assert_eq!(
            envelope["request"]["reference"],
            "release:artist|album|/music/album"
        );
        writeln!(
            socket,
            "{}",
            json!({"ok":true,"result":{"player":"phemios","status":"playing"}})
        )
        .unwrap();
    });
    let result = fixture
        .player
        .call(Request {
            query: None,
            action: Action::Play,
            reference: Some("release:artist|album|/music/album".into()),
        })
        .unwrap();
    assert_eq!(result["player"], "phemios");
    assert_eq!(result["status"], "playing");
    server.join().unwrap();
}
#[test]
fn invalid_or_unavailable_player_registrations_never_fall_back_to_cli_audio() {
    let fixture = Fixture::new();
    assert!(
        fixture
            .player
            .call(Request {
                query: None,
                action: Action::Status,
                reference: None
            })
            .is_err()
    );
    for reference in [
        "release:",
        "release:@phemios/server/other",
        "file:/music/file",
    ] {
        assert!(
            fixture
                .player
                .call(Request {
                    query: None,
                    action: Action::Play,
                    reference: Some(reference.into())
                })
                .is_err()
        );
    }
    for address in ["192.0.2.1:1234", "127.0.0.1:0"] {
        fixture.descriptor(address, &fixture.root);
        assert!(
            fixture
                .player
                .call(Request {
                    query: None,
                    action: Action::Status,
                    reference: None
                })
                .is_err()
        );
    }
    let other = fixture.root.join("other");
    fs::create_dir(&other).unwrap();
    fixture.descriptor("127.0.0.1:1", &other);
    assert!(
        fixture
            .player
            .call(Request {
                query: None,
                action: Action::Status,
                reference: None
            })
            .unwrap_err()
            .contains("catalogue")
    );
    assert!(
        fixture
            .player
            .cli(&["play".into(), "Example Album".into()])
            .is_err()
    );
    assert!(
        fixture
            .player
            .cli(&["--no-color".into(), "play".into(), "Example Album".into()])
            .is_err()
    );
    for args in [
        vec!["help", "play"],
        vec!["play", "--list-devices"],
        vec!["stats", "--json"],
    ] {
        fixture
            .player
            .cli(&args.into_iter().map(str::to_owned).collect::<Vec<_>>())
            .unwrap();
    }
}
#[test]
fn application_refusals_and_oversized_acknowledgements_remain_errors() {
    let fixture = Fixture::new();
    for reply in [
        json!({"ok":false,"error":"Account changed"}).to_string(),
        json!({"ok":true}).to_string(),
        "{".into(),
        "[]".into(),
        "x".repeat(33_000),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        fixture.descriptor(&listener.local_addr().unwrap().to_string(), &fixture.root);
        let worker = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&socket).read_line(&mut line).unwrap();
            let _ = writeln!(socket, "{reply}");
        });
        assert!(
            fixture
                .player
                .call(Request {
                    query: None,
                    action: Action::Status,
                    reference: None
                })
                .is_err()
        );
        worker.join().unwrap();
    }
}

#[test]
fn fragmented_utf8_acknowledgements_require_a_complete_frame() {
    let fixture = Fixture::new();
    let expected = json!({"caption":"é𝄞".repeat(600),"status":"idle"});
    for complete in [true, false] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        fixture.descriptor(&listener.local_addr().unwrap().to_string(), &fixture.root);
        let mut reply = json!({"ok":true,"result":expected.clone()}).to_string();
        if complete {
            reply.push('\n');
        }
        let worker = std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(3);
            let (mut socket, _) = loop {
                match listener.accept() {
                    Ok(socket) => break socket,
                    Err(error)
                        if error.kind() == std::io::ErrorKind::WouldBlock
                            && Instant::now() < deadline =>
                    {
                        std::thread::sleep(Duration::from_millis(2))
                    }
                    Err(error) => panic!("Missing player request: {error}"),
                }
            };
            socket.set_nonblocking(false).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            socket
                .set_write_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut request = String::new();
            BufReader::new(&socket).read_line(&mut request).unwrap();
            // Splits cross UTF-8 code points; a TCP read cannot be treated as a whole message.
            for chunk in reply.as_bytes().chunks(7) {
                socket.write_all(chunk).unwrap();
            }
        });
        let result = fixture.player.call(Request {
            action: Action::Status,
            reference: None,
            query: None,
        });
        worker.join().unwrap();
        if complete {
            assert_eq!(result.unwrap(), expected);
        } else {
            assert!(result.unwrap_err().contains("Incomplete"));
        }
    }
}
