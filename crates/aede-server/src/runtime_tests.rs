use super::*;
use crate::accounts_test_support::Fixture;
use crate::test_support::test_runtime;
use axum::extract::ws::WebSocketUpgrade;
use axum::routing::get;
use std::sync::mpsc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[path = "runtime_test_support.rs"]
mod support;

#[test]
fn m2_lifecycle_audit_closed_owner_retires_startup_while_another_writer_is_active() {
    use std::sync::atomic::{AtomicBool, AtomicUsize};

    let mut actual = Vec::new();
    for (phase, initially_closed, active_owner) in [
        ("already closed", true, false),
        ("closed while waiting", false, false),
        ("active owner", false, true),
    ] {
        let fixture = Fixture::new();
        let directory = fixture.0.data_dir.clone();
        let stores = [
            store::catalog_path(&directory),
            aede_core::conclusions::conclusions_path(&directory),
            aede_core::accounts::accounts_path(&directory),
            aede_core::user::user_path(&directory),
        ];
        let before = stores.each_ref().map(|path| std::fs::read(path).ok());
        let writer = StoreLock::acquire(&directory).unwrap();
        let owner = Arc::new(AtomicBool::new(initially_closed));
        let readiness = Arc::new(AtomicUsize::new(0));
        let (entered, entering) = mpsc::channel();
        let (ready, ready_at) = mpsc::channel();
        let (done, finished) = mpsc::channel();
        let closed = owner.clone();
        let announced = readiness.clone();
        let worker_directory = directory.clone();
        let worker = std::thread::spawn(move || {
            entered.send(()).unwrap();
            let result = serve_with_owner_lease(
                &worker_directory,
                ServerOptions {
                    bind: "127.0.0.1:0".parse().unwrap(),
                    tls: None,
                },
                None,
                |_| Ok(()),
                |_, _| false,
                |_, _| Ok(JobOutput::default()),
                move |address| {
                    announced.fetch_add(1, Ordering::AcqRel);
                    let _ = ready.send(address);
                },
                Some(closed),
            )
            .map_err(|error| error.to_string());
            let _ = done.send(result);
        });
        entering.recv_timeout(Duration::from_secs(2)).unwrap();
        if !initially_closed {
            // No admitted job is running: only the startup writer is unavailable.
            assert!(ready_at.recv_timeout(Duration::from_millis(100)).is_err());
            if !active_owner {
                owner.store(true, Ordering::Release);
            }
        }
        let early = finished.recv_timeout(if active_owner {
            Duration::from_millis(100)
        } else {
            Duration::from_secs(2)
        });
        let retired_under_writer = early.is_ok();
        let readiness_under_writer = readiness.load(Ordering::Acquire);
        drop(writer);
        if active_owner {
            ready_at.recv_timeout(Duration::from_secs(3)).unwrap();
            owner.store(true, Ordering::Release);
        }
        let result =
            early.unwrap_or_else(|_| finished.recv_timeout(Duration::from_secs(3)).unwrap());
        worker.join().unwrap();
        if active_owner {
            assert!(result.is_ok(), "{phase}: {result:?}");
        }
        actual.push((
            phase,
            retired_under_writer,
            readiness_under_writer,
            readiness.load(Ordering::Acquire),
            stores.each_ref().map(|path| std::fs::read(path).ok()) == before,
        ));
    }
    assert_eq!(
        actual,
        [
            ("already closed", true, 0, 0, true),
            ("closed while waiting", true, 0, 0, true),
            ("active owner", false, 0, 1, true),
        ]
    );
}

#[cfg(unix)]
#[test]
fn m2_strict_audit_atomic_store_replacements_with_equal_dates_and_sizes_reload_once() {
    use aede_core::{
        conclusions::{self, Conclusions},
        fingerprint::Fingerprint,
    };

    test_runtime().block_on(async {
        for replace_conclusions in [false, true] {
            let fixture = Fixture::new();
            let state = &fixture.0;
            let path = store::catalog_path(&state.data_dir);
            let conclusion_path = conclusions::conclusions_path(&state.data_dir);
            let mut catalog = state.catalog.read().await.clone().unwrap();
            catalog.scanned_at = 100;
            catalog.files[0].mtime = 1;
            catalog.files[0].fingerprint = Some(Fingerprint { data: "old".into(), seconds: 60 });
            store::save_catalog_only(&catalog, &path).unwrap();
            conclusions::save(&Conclusions::from_catalog(&catalog), &conclusion_path).unwrap();
            *state.catalog.write().await = store::load(&path).unwrap();
            let mut known = storage_stamp(&path);
            *state.loaded_stamp.write().await = known;
            assert_eq!(state.catalog.read().await.as_ref().unwrap().files[0].fingerprint.as_ref().unwrap().data, "old");
            let mut events = state.events.subscribe();
            let target = if replace_conclusions { &conclusion_path } else { &path };
            let retained = if replace_conclusions { &path } else { &conclusion_path };
            let retained_before = std::fs::read(retained).unwrap();
            let previous = std::fs::metadata(target).unwrap();
            let staging = state.data_dir.join("staged-publication.json");
            {
                let _writer = StoreLock::try_acquire(&state.data_dir).unwrap();
                if replace_conclusions {
                    catalog.files[0].fingerprint.as_mut().unwrap().data = "new".into();
                    conclusions::save(&Conclusions::from_catalog(&catalog), &staging).unwrap();
                } else {
                    catalog.scanned_at = 101;
                    store::save_catalog_only(&catalog, &staging).unwrap();
                }
                std::fs::File::options().write(true).open(&staging).unwrap()
                    .set_times(std::fs::FileTimes::new().set_modified(previous.modified().unwrap())).unwrap();
                assert_eq!(std::fs::metadata(&staging).unwrap().len(), previous.len());
                std::fs::rename(&staging, target).unwrap();
            }
            assert_eq!(stamp(target), Some((previous.modified().unwrap(), previous.len())));
            let replacement = std::fs::read(target).unwrap();
            let expected_date = catalog.scanned_at;
            let expected_fingerprint = if replace_conclusions { "new" } else { "old" };
            let mut failure = None;
            refresh_catalog(&path, state, &mut known, &mut failure).await;
            {
                let published = state.catalog.read().await;
                let published = published.as_ref().unwrap();
                assert_eq!((published.scanned_at, published.files[0].fingerprint.as_ref().unwrap().data.as_str()),
                    (expected_date, expected_fingerprint), "replace conclusions={replace_conclusions}");
            }
            assert!(matches!(events.try_recv().unwrap(), CatalogEvent::CatalogChanged { scanned_at: Some(date) } if date == expected_date));
            refresh_catalog(&path, state, &mut known, &mut failure).await;
            assert!(events.try_recv().is_err(), "one external publication must produce one event");
            assert_eq!(std::fs::read(target).unwrap(), replacement);
            assert_eq!(std::fs::read(retained).unwrap(), retained_before);
        }
    });
}

#[test]
fn local_http_shutdown_waits_for_the_upgraded_socket_to_release_its_slot() {
    test_runtime().block_on(async {
        let mut state = crate::test_support::sample_state();
        state.connection_slots = Arc::new(Semaphore::new(1));
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let address = listener.local_addr().unwrap();
        let (release_socket, released_socket) = tokio::sync::oneshot::channel();
        let released_socket = Arc::new(std::sync::Mutex::new(Some(released_socket)));
        let application = Router::new().route(
            "/upgrade",
            get(move |upgrade: WebSocketUpgrade| {
                let released_socket = released_socket.clone();
                async move {
                    upgrade.on_upgrade(move |socket| async move {
                        let released = released_socket.lock().unwrap().take().unwrap();
                        let _ = released.await;
                        drop(socket);
                    })
                }
            }),
        );
        let shutdown_receiver = state.shutdown.subscribe();
        let server_state = state.clone();
        let mut server = tokio::spawn(async move {
            serve_connections(listener, None, application, &server_state, shutdown_receiver).await
        });
        let mut client = tokio::net::TcpStream::connect(address).await.unwrap();
        client
            .write_all(
                format!("GET /upgrade HTTP/1.1\r\nHost: {address}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n")
                    .as_bytes(),
            )
            .await
            .unwrap();
        let response = support::response_headers(&mut client).await;
        assert!(response.starts_with(b"HTTP/1.1 101"));
        assert_eq!(state.connection_slots.available_permits(), 0);
        state.shutdown.send(()).unwrap();
        let early_result = tokio::time::timeout(Duration::from_millis(50), &mut server).await;
        let waited_for_upgrade = early_result.is_err();
        release_socket.send(()).unwrap();
        let result = match early_result {
            Ok(result) => result,
            Err(_) => tokio::time::timeout(Duration::from_secs(2), server)
                .await
                .expect("the released socket must allow shutdown"),
        };
        result.unwrap().unwrap();
        assert!(
            waited_for_upgrade,
            "a WebSocket callback remains part of graceful shutdown"
        );
        assert_eq!(state.connection_slots.available_permits(), 1);
    });
}

#[test]
fn local_http_admission_counts_clients_with_incomplete_headers() {
    test_runtime().block_on(async {
        let mut fixture = Fixture::new();
        fixture.0.connection_slots = Arc::new(Semaphore::new(1));
        let state = fixture.0.clone();
        let (address, shutdown, server) = support::start_http(state.clone()).await;
        let mut client = tokio::net::TcpStream::connect(address).await.unwrap();
        client
            .write_all(b"GET /api/v1/catalog HTTP/1.1\r\n")
            .await
            .unwrap();
        let admitted = tokio::time::timeout(Duration::from_millis(500), async {
            while state.connection_slots.available_permits() != 0 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .is_ok();
        drop(client);
        shutdown.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(2), server)
            .await
            .expect("an incomplete header must not hold shutdown")
            .unwrap()
            .unwrap();
        assert!(
            admitted,
            "an admitted HTTP client must hold a connection slot"
        );
        assert_eq!(state.connection_slots.available_permits(), 1);
    });
}

#[test]
fn an_already_requested_shutdown_stops_a_catalog_watcher_before_its_first_poll() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let watcher = watch_catalog(store::catalog_path(&fixture.0.data_dir), fixture.0.clone());
        assert!(fixture.0.shutdown.send(()).is_ok());
        tokio::time::timeout(Duration::from_millis(200), watcher)
            .await
            .expect("the watcher must observe shutdown requested before its first poll");
    });
}

#[test]
fn local_http_shutdown_waits_for_an_accepted_synchronous_scan() {
    test_runtime().block_on(async {
        let mut fixture = Fixture::new();
        let accounts = fixture.accounts();
        let (principal, _) = auth::start_session(
            &fixture.0,
            &accounts,
            accounts.find("operator").unwrap(),
        )
        .unwrap();
        let (release, released) = mpsc::channel();
        let released = std::sync::Mutex::new(released);
        fixture.0.admin.as_mut().unwrap().scan = Arc::new(move |_| {
            released
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(3))
                .map_err(|failure| failure.to_string())
        });
        let mut activity = fixture.0.events.subscribe();
        let (address, shutdown, mut server) = support::start_http(fixture.0.clone()).await;
        let mut client = tokio::net::TcpStream::connect(address).await.unwrap();
        client
            .write_all(
                format!(
                    "POST /api/admin/v1/scan HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    auth::session_token(&principal),
                )
                .as_bytes(),
            )
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                tokio::select! {
                    event = activity.recv() => {
                        match event.unwrap() {
                            CatalogEvent::TaskStarted { task_kind: "scan", .. } => break,
                            CatalogEvent::CatalogChanged { .. } => {
                                panic!("the watcher reloaded the already loaded fixture before scan acceptance");
                            }
                            _ => {},
                        }
                    }
                    response = support::response_headers(&mut client) => {
                        panic!("scan returned before acceptance: {}", String::from_utf8_lossy(&response));
                    }
                }
            }
        })
        .await
        .expect("the synchronous scan must be accepted");
        shutdown.send(()).unwrap();
        let early_result = tokio::time::timeout(Duration::from_millis(50), &mut server).await;
        let waited_for_scan = early_result.is_err();
        release.send(()).unwrap();
        let result = match early_result {
            Ok(result) => result,
            Err(_) => tokio::time::timeout(Duration::from_secs(2), server)
                .await
                .expect("shutdown must finish after the scan"),
        };
        result.unwrap().unwrap();
        let mut response = Vec::new();
        client.read_to_end(&mut response).await.unwrap();
        assert!(waited_for_scan, "shutdown must preserve the accepted scan");
        assert!(String::from_utf8(response).unwrap().starts_with("HTTP/1.1 200"));
    });
}

#[test]
fn local_http_shutdown_does_not_wait_for_an_unfinished_get_body() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let accounts = fixture.accounts();
        let (principal, _) = auth::start_session(
            &fixture.0,
            &accounts,
            accounts.find("alice").unwrap(),
        )
        .unwrap();
        let (address, shutdown, mut server) = support::start_http(fixture.0.clone()).await;
        let mut client = tokio::net::TcpStream::connect(address).await.unwrap();
        client
            .write_all(
                format!(
                    "GET /api/v1/status HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {}\r\nContent-Length: 100\r\n\r\n",
                    auth::session_token(&principal),
                )
                .as_bytes(),
            )
            .await
            .unwrap();
        let _ = support::response_headers(&mut client).await;
        shutdown.send(()).unwrap();
        let stopped = tokio::time::timeout(Duration::from_secs(2), &mut server).await;
        let stopped_without_body = stopped.is_ok();
        drop(client);
        match stopped {
            Ok(result) => result.unwrap().unwrap(),
            Err(_) => tokio::time::timeout(Duration::from_secs(2), server)
                .await
                .expect("dropping the incomplete client must release shutdown")
                .unwrap()
                .unwrap(),
        }
        assert!(
            stopped_without_body,
            "an unfinished GET body must not hold shutdown"
        );
    });
}

#[test]
fn runtime_shutdown_is_bounded_while_a_blocking_worker_is_stalled() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let (entered_at_worker, entered) = mpsc::channel();
    let (release, released_to_worker) = mpsc::channel();
    let (finished_by_worker, finished) = mpsc::channel();
    runtime.spawn_blocking(move || {
        entered_at_worker.send(()).unwrap();
        released_to_worker.recv().unwrap();
        finished_by_worker.send(()).unwrap();
    });
    entered.recv_timeout(Duration::from_secs(1)).unwrap();

    let started = Instant::now();
    shutdown_runtime(runtime, Duration::from_millis(50));
    assert!(started.elapsed() < Duration::from_secs(1));

    // `shutdown_timeout` does not cancel blocking work. Release this fixture
    // and observe its exit so it cannot survive into another test.
    release.send(()).unwrap();
    finished.recv_timeout(Duration::from_secs(1)).unwrap();
}
