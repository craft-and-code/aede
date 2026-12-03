//! The server's operating boundaries must be discoverable without its source.

use std::process::Command;

#[test]
fn m2_lifecycle_audit_desktop_eof_retires_bootstrap_under_an_external_writer() {
    use aede_core::{accounts, conclusions, sources, store, store_lock::StoreLock, user};
    use std::io::Write;
    use std::process::{Child, Stdio};
    use std::time::{Duration, Instant};

    struct Directory(std::path::PathBuf);
    impl Drop for Directory {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    struct Process(Option<Child>);
    impl Drop for Process {
        fn drop(&mut self) {
            if let Some(child) = &mut self.0 {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }
    let directory = Directory(std::env::temp_dir().join(format!(
        "aede-desktop-startup-{}",
        accounts::random_token().unwrap()
    )));
    std::fs::create_dir(&directory.0).unwrap();
    let stores = [
        store::catalog_path(&directory.0),
        accounts::accounts_path(&directory.0),
        conclusions::conclusions_path(&directory.0),
        sources::sources_path(&directory.0),
        user::user_path(&directory.0),
    ];
    let before = stores.each_ref().map(|path| std::fs::read(path).ok());
    let writer = StoreLock::acquire(&directory.0).unwrap();
    let child = Command::new(env!("CARGO_BIN_EXE_aede"))
        .args(["serve", "--port=0"])
        .arg(format!("--data={}", directory.0.display()))
        .env("AEDE_DESKTOP_LEASE", "1")
        .env("NO_COLOR", "1")
        .env_remove("AEDE_ADMIN_TOKEN")
        .env_remove("AEDE_DELEGATED_CHILD")
        .env_remove("AEDE_DELEGATED_DATA_DIR")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut process = Process(Some(child));
    let child = process.0.as_mut().unwrap();
    let mut input = child.stdin.take().unwrap();
    input
        .write_all(b"{\"username\":\"desktop-test\",\"password\":\"desktop-test-password-123\"}\n")
        .unwrap();
    drop(input);
    let deadline = Instant::now() + Duration::from_secs(3);
    while child.try_wait().unwrap().is_none() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    let retired_under_writer = child.try_wait().unwrap().is_some();
    let before_release = stores.each_ref().map(|path| std::fs::read(path).ok());
    // Release even on the current failure so the subprocess can finish its normal cleanup.
    drop(writer);
    let deadline = Instant::now() + Duration::from_secs(5);
    while child.try_wait().unwrap().is_none() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    if child.try_wait().unwrap().is_none() {
        child.kill().unwrap();
    }
    let output = process.0.take().unwrap().wait_with_output().unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(before_release, before, "waiting startup changed stores");
    assert!(!stderr.contains("invalid desktop bootstrap"), "{stderr}");
    assert!(
        retired_under_writer,
        "EOF startup waited for the other writer: {stdout} {stderr}"
    );
    assert!(
        !stdout.contains("\"desktopProtocol\""),
        "retired startup announced readiness: {stdout}"
    );
    assert_eq!(
        stores.each_ref().map(|path| std::fs::read(path).ok()),
        before,
        "a retired bootstrap published stores"
    );
}

fn help(args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_aede"))
        .args(args)
        .env("NO_COLOR", "1")
        .output()
        .expect("run command help");
    assert!(output.status.success(), "{:?}", output.stderr);
    String::from_utf8(output.stdout).expect("UTF-8 help")
}

fn refusal(args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_aede"))
        .args(args)
        .env("NO_COLOR", "1")
        .output()
        .expect("run invalid server command");
    assert!(!output.status.success(), "{args:?} unexpectedly succeeded");
    String::from_utf8(output.stderr).expect("UTF-8 error")
}

#[test]
fn server_help_explains_setup_administration_and_the_local_access_boundary() {
    let page = help(&["help", "serve"]);
    assert_eq!(page, help(&["serve", "--help"]));
    for required in [
        "127.0.0.1:8787",
        "0..=65535",
        "--port 0",
        "--bind",
        "literal IP",
        "non-loopback",
        "--tls-cert",
        "--tls-key",
        "--authority",
        "HTTPS",
        "PEM",
        "HOST:PORT",
        "NAT",
        "aede scan <folder>",
        "AEDE_HOME",
        "same data directory",
        "AEDE_ADMIN_TOKEN",
        "32 ASCII",
        "POST /api/admin/v1/scan",
        "POST /api/admin/v1/fetch",
        "GET /api/admin/v1/tasks/<id>",
        "POST /api/admin/v1/tasks/<id>/cancel",
        "PUT /api/admin/v1/annotation?ref=<token>",
        "POST/GET\n  /api/admin/v1/history",
        "GET/PUT/DELETE /api/admin/v1/collection?name=<name>",
        "user.json",
        "persistent playlists",
        "GET /api/v1/albums",
        "/api/v1/doctor",
        "/api/v1/from?name=<artist>",
        "crates/aede-server/README.md",
        "Authorization: Bearer",
        "Ctrl-C",
        "SIGTERM",
        "Windows",
        "native audio playback",
        "GET /api/me/v1/playback",
        "f32le",
        "docs/server/playback.md",
        "accounts",
        "remote access",
        "docs/operating.md",
        "docs/api.md",
    ] {
        assert!(page.contains(required), "missing {required:?}:\n{page}");
    }
}

#[test]
fn server_refuses_insecure_or_ambiguous_remote_options_before_startup() {
    for (arguments, required) in [
        (
            vec!["serve", "--bind", "192.0.2.10"],
            "non-loopback --bind requires",
        ),
        (
            vec!["serve", "--tls-cert", "certificate.pem"],
            "must be provided together",
        ),
        (
            vec![
                "serve",
                "--port=0",
                "--tls-cert=certificate.pem",
                "--tls-key=private-key.pem",
                "--authority=music.example.test:8443",
            ],
            "--port=0 cannot be used with TLS",
        ),
        (
            vec![
                "serve",
                "--tls-cert=certificate.pem",
                "--tls-key=private-key.pem",
                "--authority=https://music.example.test:8443",
            ],
            "--authority expects",
        ),
    ] {
        let error = refusal(&arguments);
        assert!(error.contains(required), "{arguments:?}: {error}");
    }

    let error = refusal(&["stats", "--bind", "127.0.0.1"]);
    assert!(
        error.contains("--bind applies to serve"),
        "a listener option must not be accepted by another command: {error}"
    );
}

#[test]
fn cancellation_help_explains_which_tasks_can_stop_and_how_to_find_them() {
    let page = help(&["help", "cancel"]);
    assert_eq!(page, help(&["cancel", "--help"]));
    for required in [
        "scan or fetch",
        "print a task ID",
        "same data directory",
        "--data",
        "restarts",
        "Ctrl-C",
        "does not cancel",
        "130",
        "HTTP",
        "already saved",
        "Unix",
        "Windows",
        "no server",
    ] {
        assert!(page.contains(required), "missing {required:?}:\n{page}");
    }
}

#[test]
fn long_command_help_makes_delegation_and_explicit_cancellation_discoverable() {
    for command in ["scan", "fetch"] {
        let page = help(&["help", command]);
        for required in [
            "Unix",
            "same data directory",
            "Ctrl-C",
            "does not cancel",
            "aede cancel <task-id>",
            "no server",
        ] {
            assert!(page.contains(required), "missing {required:?}:\n{page}");
        }
    }
}

#[test]
fn help_exposes_the_server_guide_and_complete_data_directory_precedence() {
    let page = help(&["help"]);
    for required in [
        "aede help serve",
        "AEDE_HOME",
        "XDG_DATA_HOME",
        "~/.local/share/aede",
    ] {
        assert!(page.contains(required), "missing {required:?}:\n{page}");
    }
    let fetch = help(&["help", "fetch"]);
    assert!(fetch.contains("--data <folder>"), "{fetch}");
}
