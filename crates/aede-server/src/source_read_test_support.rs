//! Pause a source-store read after session admission, scoped to one test server.
#![cfg(unix)]

use crate::accounts_test_support::http;
use std::net::SocketAddr;
use std::sync::{Mutex, mpsc};
use std::time::Duration;

#[derive(Default)]
pub(super) struct Pause {
    next: Mutex<Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>>,
}

impl Pause {
    fn arm(&self) -> (mpsc::Receiver<()>, mpsc::Sender<()>) {
        let (entered, ready) = mpsc::channel();
        let (release, resume) = mpsc::channel();
        let mut next = self.next.lock().unwrap();
        assert!(next.is_none(), "a source read is already paused");
        *next = Some((entered, resume));
        (ready, release)
    }

    pub(super) fn before_read(&self) {
        let next = self.next.lock().unwrap().take();
        if let Some((entered, resume)) = next {
            let _ = entered.send(());
            // Dropping the release sender also unblocks assertion unwinding.
            assert!(
                !matches!(
                    resume.recv_timeout(Duration::from_secs(12)),
                    Err(mpsc::RecvTimeoutError::Timeout)
                ),
                "the source read pause was not released"
            );
        }
    }
}

pub(super) fn logout_during_source_read(
    address: SocketAddr,
    token: &str,
    method: &'static str,
    route: &'static str,
    body: String,
    state: &crate::ApiState,
) -> (u16, serde_json::Value, String) {
    let (ready, release) = state.source_read_pause.arm();
    let supplied_token = token.to_owned();
    let (finished, result) = mpsc::channel();
    let request = std::thread::spawn(move || {
        let _ = finished.send(http(address, method, route, Some(&supplied_token), &body));
    });
    if let Err(failure) = ready.recv_timeout(Duration::from_secs(3)) {
        drop(release);
        drop(state.source_read_pause.next.lock().unwrap().take());
        let response = result.recv_timeout(Duration::from_secs(12));
        if response.is_ok() {
            request.join().unwrap();
        }
        panic!("the mutation never reached its source read: {failure:?}; {response:?}");
    }
    let logout = http(address, "DELETE", "/api/auth/v1/session", Some(token), "");
    drop(release);
    let response = result
        .recv_timeout(Duration::from_secs(12))
        .expect("the released mutation must finish");
    request.join().unwrap();
    assert_eq!(logout.0, 204, "{logout:?}");
    response
}
