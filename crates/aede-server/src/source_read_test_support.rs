//! Pause a real source-store read after session admission, without a production hook.
#![cfg(unix)]

use crate::accounts_test_support::http;
use std::io::Write;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

pub(super) fn logout_during_source_read(
    address: SocketAddr,
    token: &str,
    method: &'static str,
    route: &'static str,
    body: String,
    path: &Path,
) -> (u16, serde_json::Value, String) {
    let bytes = std::fs::read(path).unwrap();
    let original = path.with_extension("paused-read-original");
    std::fs::rename(path, &original).unwrap();
    assert!(
        std::process::Command::new("mkfifo")
            .arg(path)
            .status()
            .unwrap()
            .success()
    );
    let (opened, opening) = mpsc::channel();
    let fifo = path.to_path_buf();
    let writer = std::thread::spawn(move || {
        let _ = opened.send(std::fs::OpenOptions::new().write(true).open(fifo));
    });
    let supplied_token = token.to_owned();
    let (finished, result) = mpsc::channel();
    let request = std::thread::spawn(move || {
        let _ = finished.send(http(address, method, route, Some(&supplied_token), &body));
    });
    let mut pipe = match opening.recv_timeout(Duration::from_secs(3)) {
        Ok(Ok(pipe)) => pipe,
        failure => {
            // Release the writer even if the request refused before opening
            // sources. Closing its descriptor also releases a pending reader.
            let wake = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(path);
            let pending = opening.recv_timeout(Duration::from_secs(3));
            std::fs::remove_file(path).unwrap();
            std::fs::rename(&original, path).unwrap();
            drop(pending);
            drop(wake);
            writer.join().unwrap();
            let response = result.recv_timeout(Duration::from_secs(12));
            if response.is_ok() {
                request.join().unwrap();
            }
            panic!("the mutation never reached its source read: {failure:?}; {response:?}");
        }
    };
    // Opening the write-only FIFO proves the real worker has entered its
    // source read. Keep EOF pending until logout is observable and the normal
    // destination is restored, so publication tests ordinary regular files.
    let logout = http(address, "DELETE", "/api/auth/v1/session", Some(token), "");
    std::fs::remove_file(path).unwrap();
    std::fs::rename(&original, path).unwrap();
    let supplied = pipe.write_all(&bytes);
    drop(pipe);
    writer.join().unwrap();
    let response = result
        .recv_timeout(Duration::from_secs(12))
        .expect("the released mutation must finish");
    request.join().unwrap();
    assert_eq!(logout.0, 204, "{logout:?}");
    supplied.unwrap();
    response
}
