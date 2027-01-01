use super::*;

#[test]
fn scan_and_media_requests_preserve_their_distinct_folder_contracts() {
    let root = std::env::current_dir()
        .unwrap()
        .into_os_string()
        .into_string()
        .unwrap();
    let bounded = format!("{root}/{}", "x".repeat(4096 - root.len() - 1));
    let scan = |folders, unavailable_folders, replace| {
        JobRequest::Scan(ScanRequest {
            folders,
            unavailable_folders,
            replace,
            ..Default::default()
        })
        .validate()
    };
    assert!(scan(vec![], vec![root.clone()], false).is_ok());
    assert!(scan(vec![bounded.clone(); 64], vec![root.clone(); 64], true).is_ok());
    let rejected = scan(vec![], vec![root.clone()], true).unwrap_err();
    assert_eq!(rejected.message, "replace requires at least one folder");
    for bad in [
        vec![root.clone(); 65],
        vec![format!("{bounded}é")],
        vec!["relative".into()],
        vec![format!("{root}\0")],
    ] {
        for result in [scan(bad.clone(), vec![], false), scan(vec![], bad, false)] {
            let err = result.unwrap_err();
            assert_eq!(err.status, StatusCode::BAD_REQUEST);
            assert_eq!(err.code, "invalid_parameters");
            assert_eq!(
                err.message,
                "folders must contain at most 64 absolute server paths of at most 4096 bytes without NUL"
            );
        }
    }
    for (targets, valid) in [
        (vec![bounded.clone()], true),
        (vec![format!("{bounded}x")], false),
        (vec![root; 2], false),
        (vec![], false),
        (vec!["relative".into()], false),
    ] {
        let media = MediaJobRequest {
            targets,
            drawing: None,
            track: None,
            force: false,
            threads: Some(64),
        };
        for job in [
            JobRequest::Analyze(media.clone()),
            JobRequest::Spectrum(media),
        ] {
            assert_eq!(job.validate().is_ok(), valid);
        }
    }
}

#[test]
fn m2_nested_object_audit_job_credentials_and_drawing_require_named_fields() {
    let mut rejected =
        vec![decode::<FetchRequest>(br#"{"service_keys":["example-key",null]}"#).is_err()];
    assert!(decode::<FetchRequest>(br#"{"service_keys":{"fanarttv":"example-key"}}"#).is_ok());
    assert!(decode::<FetchRequest>(br#"{"service_keys":null}"#).is_ok());
    assert!(
        decode::<FetchRequest>(br#"{"service_keys":{"fanarttv":"first","fanarttv":"second"}}"#)
            .is_err()
    );
    assert!(decode::<FetchRequest>(br#"{"service_keys":{"unsupported":true}}"#).is_err());
    let drawing = serde_json::json!([1200, 627, "custom", [[106, 130, 52]]]);
    for generation in [false, true] {
        let mut input = if generation {
            serde_json::json!({"steps":["spectrum"],"drawing":drawing})
        } else {
            serde_json::json!({"release":"release:/music/example","drawing":drawing})
        };
        let refusal = if generation {
            decode::<GenerationInput>(&serde_json::to_vec(&input).unwrap()).is_err()
        } else {
            decode::<MediaSelection>(&serde_json::to_vec(&input).unwrap()).is_err()
        };
        rejected.push(refusal);
        input["drawing"] = serde_json::json!({
            "width":1200,"height":627,"palette":"custom","colors":[[106,130,52]]
        });
        let accepted = if generation {
            decode::<GenerationInput>(&serde_json::to_vec(&input).unwrap()).is_ok()
        } else {
            decode::<MediaSelection>(&serde_json::to_vec(&input).unwrap()).is_ok()
        };
        assert!(
            accepted,
            "named drawing and RGB arrays remain valid: {input}"
        );
    }
    assert!(
        rejected.iter().all(|refusal| *refusal),
        "credentials/media/generation positional refusals: {rejected:?}"
    );
}

pub(crate) fn mark_running_enrichment(state: &ApiState) {
    state
        .jobs
        .insert(1, JobRequest::Fetch(FetchRequest::default()).kind())
        .unwrap();
    state.jobs.running(1).unwrap();
}
use crate::Admin;
use std::io::{Read, Write};
use std::sync::atomic::AtomicUsize;

const TOKEN: &str = "a_private_test_token_of_at_least_32_characters";

pub(super) fn state(
    run: impl Fn(JobRequest, Arc<AtomicBool>) -> Result<JobOutput, String> + Send + Sync + 'static,
) -> ApiState {
    let mut state = crate::test_support::sample_state();
    state.admin = Some(Admin {
        token: TOKEN.into(),
        data_dir: std::env::temp_dir().join(format!("aede_job_no_catalog_{}", std::process::id())),
        scan: Arc::new(|_| Ok(())),
        job: Arc::new(run),
    });
    state
}

fn request(method: &str, uri: &str, body: impl Into<Body>) -> Request {
    Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", format!("Bearer {TOKEN}"))
        .body(body.into())
        .unwrap()
}

pub(super) fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap()
}

#[test]
fn cancelled_scan_waiter_keeps_activity_until_the_actual_worker_stops() {
    runtime().block_on(async {
        let (started, received) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel();
        let released = std::sync::Mutex::new(released);
        let state = state(move |_, _| {
            started.send(()).unwrap();
            released
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(3))
                .unwrap();
            Ok(JobOutput::default())
        });
        let cancellation = state.jobs.insert(1, "scan").unwrap();
        let waiter = tokio::spawn(run_job(
            state.clone(),
            1,
            JobRequest::Scan(ScanRequest::default()),
            cancellation,
            state.admin.as_ref().unwrap().job.clone(),
        ));
        tokio::task::spawn_blocking(move || received.recv_timeout(Duration::from_secs(3)).unwrap())
            .await
            .unwrap();
        let active_before_abort = state.scan_activity.is_running();
        waiter.abort();
        let _ = waiter.await;
        let active_after_abort = state.scan_activity.is_running();
        release.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(3), async {
            while state.scan_activity.is_running() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert!(active_before_abort);
        assert!(
            active_after_abort,
            "aborting the waiter cannot stop the blocking scan worker"
        );
    });
}

pub(super) async fn accepted_id(response: Response) -> u64 {
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    let bytes = to_bytes(response.into_body(), MAX_BODY).await.unwrap();
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let id = value["task_id"].as_u64().unwrap();
    assert_eq!(value["status_url"], format!("/api/admin/v1/tasks/{id}"));
    id
}

#[test]
fn every_job_route_requires_the_token_and_refuses_browser_origins() {
    runtime().block_on(async {
        let called = Arc::new(AtomicUsize::new(0));
        let count = called.clone();
        let state = state(move |_, _| {
            count.fetch_add(1, Ordering::Relaxed);
            Ok(JobOutput::default())
        });
        for browser in [false, true] {
            for (method, path) in [
                ("POST", "/api/admin/v1/scan"),
                ("POST", "/api/admin/v1/fetch"),
                ("GET", "/api/admin/v1/tasks/1"),
                ("POST", "/api/admin/v1/tasks/1/cancel"),
            ] {
                let mut req = request(method, path, "{}");
                if browser {
                    req.headers_mut()
                        .insert("origin", "http://localhost".parse().unwrap());
                } else {
                    req.headers_mut().remove("authorization");
                }
                let error = match path {
                    "/api/admin/v1/scan" => scan_route(State(state.clone()), req).await.err(),
                    "/api/admin/v1/fetch" => fetch_route(State(state.clone()), req).await.err(),
                    "/api/admin/v1/tasks/1" => {
                        task_route(State(state.clone()), Path("1".into()), req)
                            .await
                            .err()
                    }
                    _ => cancel_route(State(state.clone()), Path("1".into()), req)
                        .await
                        .err(),
                }
                .expect("unauthorized route");
                assert_eq!(error.status, StatusCode::UNAUTHORIZED);
            }
        }
        assert_eq!(called.load(Ordering::Relaxed), 0);
    });
}

#[test]
fn invalid_json_options_are_rejected_before_any_job_starts() {
    runtime().block_on(async {
        let called = Arc::new(AtomicUsize::new(0));
        let count = called.clone();
        let state = state(move |_, _| {
            count.fetch_add(1, Ordering::Relaxed);
            Ok(JobOutput::default())
        });
        for payload in [
            "",
            "[]",
            "null",
            "{",
            r#"{"command":"reset"}"#,
            r#"{"data":"/tmp/other"}"#,
            r#"{"full":1}"#,
            r#"{"full":true,"full":false}"#,
            r#"{"size":"500"}"#,
            r#"{"covers":true,"size":"999"}"#,
            r#"{"banners":true}"#,
            r#"{"no_logo":true}"#,
            r#"{"fanart":true,"logos":true,"no_logo":true}"#,
            r#"{"targets":[""]}"#,
        ] {
            let error = fetch_route(
                State(state.clone()),
                request("POST", "/api/admin/v1/fetch", payload),
            )
            .await
            .expect_err(payload);
            assert_eq!(error.status, StatusCode::BAD_REQUEST, "{payload}");
        }
        for payload in [
            r#"{"threads":65}"#,
            r#"{"replace":true}"#,
            r#"{"folders":["relative/path"]}"#,
            r#"{"data":"/tmp/other"}"#,
        ] {
            let error = scan_route(
                State(state.clone()),
                request("POST", "/api/admin/v1/scan", payload),
            )
            .await
            .expect_err(payload);
            assert_eq!(error.status, StatusCode::BAD_REQUEST, "{payload}");
        }
        let oversized = " ".repeat(MAX_BODY + 1);
        let error = fetch_route(
            State(state.clone()),
            request("POST", "/api/admin/v1/fetch", oversized),
        )
        .await
        .err()
        .unwrap();
        assert_eq!(error.code, "invalid_body");
        assert_eq!(called.load(Ordering::Relaxed), 0);
        assert!(state.jobs.data.lock().unwrap().tasks.is_empty());
    });
}

#[test]
fn contradictory_label_logo_requests_are_refused_before_enrichment_admission() {
    runtime().block_on(async {
        let requests = Arc::new(Mutex::new(Vec::new()));
        let received = requests.clone();
        let state = state(move |request, _| {
            received.lock().unwrap().push(request);
            Ok(JobOutput::default())
        });
        for musicbrainz in [false, true] {
            let payload = serde_json::json!({
                "fanart": true,
                "logos": true,
                "no_label_logo": true,
                "musicbrainz": musicbrainz,
                "dry_run": true,
            })
            .to_string();
            let error = fetch_route(
                State(state.clone()),
                request("POST", "/api/admin/v1/fetch", payload),
            )
            .await
            .expect_err("the requested logo family is also excluded");
            assert_eq!(error.status, StatusCode::BAD_REQUEST);
            assert_eq!(error.code, "invalid_parameters");
        }
        assert!(requests.lock().unwrap().is_empty());
        assert!(state.jobs.data.lock().unwrap().tasks.is_empty());

        for musicbrainz in [false, true] {
            let payload = serde_json::json!({
                "fanart": true,
                "no_label_logo": true,
                "musicbrainz": musicbrainz,
                "dry_run": true,
            })
            .to_string();
            let response = fetch_route(
                State(state.clone()),
                request("POST", "/api/admin/v1/fetch", payload),
            )
            .await
            .unwrap_or_else(|_| panic!("a family may be excluded without also requesting logos"));
            accepted_id(response).await;
        }
        wait_for_jobs(&state).await;
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        for musicbrainz in [false, true] {
            assert!(requests.iter().any(|request| {
                matches!(request, JobRequest::Fetch(fetch)
                    if fetch.fanart && fetch.no_label_logo && !fetch.logos
                    && fetch.musicbrainz == musicbrainz && fetch.dry_run)
            }));
        }
    });
}

#[test]
fn parameterized_scans_and_fetches_use_the_typed_requests() {
    runtime().block_on(async {
        let requests = Arc::new(Mutex::new(Vec::new()));
        let received = requests.clone();
        let state = state(move |request, _| { received.lock().unwrap().push(request); Ok(JobOutput::default()) });
        let folder = std::env::temp_dir()
            .join("aede_job_typed_request")
            .to_string_lossy()
            .into_owned();
        let scan_request = serde_json::json!({
            "folders": [&folder],
            "replace": true,
            "full": true,
            "threads": 2,
            "include_hidden": true,
            "follow_symlinks": true,
        })
        .to_string();
        let scan = scan_route(
            State(state.clone()),
            request("POST", "/api/admin/v1/scan", scan_request),
        )
        .await
        .unwrap_or_else(|_| panic!("accepted scan"));
        let scan_id = accepted_id(scan).await;
        let fetch = fetch_route(State(state.clone()), request("POST", "/api/admin/v1/fetch", r#"{"targets":["AC/DC","--data=/other"],"covers":true,"size":"1200","lang":"fr,en","yes":true,"dry_run":true}"#)).await.unwrap_or_else(|_| panic!("accepted fetch"));
        let fetch_id = accepted_id(fetch).await;
        wait_for_jobs(&state).await;
        assert_ne!(scan_id, fetch_id);
        let requests = requests.lock().unwrap();
        assert!(requests.iter().any(|job| matches!(job, JobRequest::Scan(scan) if scan.replace && scan.full && scan.include_hidden && scan.follow_symlinks && scan.threads == Some(2) && scan.folders == [folder.as_str()])));
        assert!(requests.iter().any(|job| matches!(job, JobRequest::Fetch(fetch) if fetch.covers && fetch.yes && fetch.dry_run && fetch.targets == ["AC/DC", "--data=/other"] && fetch.size.as_deref() == Some("1200") && fetch.lang.as_deref() == Some("fr,en"))));
        assert_eq!(state.jobs.get(scan_id).unwrap_or_else(|_| panic!("scan status")).status, Status::Completed);
    });
}

#[test]
fn fingerprint_task_only_accepts_empty_objects_and_reports_large_catalog_progress() {
    runtime().block_on(async {
        let state = state(|job, _| {
            let JobRequest::Fingerprint(progress) = job else {
                panic!("expected a local fingerprint task")
            };
            progress.report(0, 20_000, 0);
            progress.report(19_999, 20_000, 2);
            progress.report(19_998, 20_000, 2);
            Ok(JobOutput::default())
        });
        let route = "/api/admin/v1/fingerprint";
        for body in [r#"{"identify":true}"#, "[]", ""] {
            let rejected = fingerprint_route(State(state.clone()), request("POST", route, body))
                .await
                .expect_err("reject nonempty or invalid input");
            assert_eq!(rejected.status, StatusCode::BAD_REQUEST);
        }
        let accepted = fingerprint_route(State(state.clone()), request("POST", route, "{}"))
            .await
            .unwrap_or_else(|_| panic!("accepted fingerprint task"));
        let id = accepted_id(accepted).await;
        wait_for_jobs(&state).await;
        let task = state.jobs.get(id).unwrap_or_else(|_| panic!("task status"));
        assert_eq!(task.task_kind, "fingerprint");
        assert_eq!(task.status, Status::Completed);
        let progress = task.progress.expect("numeric progress");
        assert_eq!(progress.phase, "fingerprint");
        assert_eq!(
            (progress.done, progress.total, progress.failed),
            (19_999, 20_000, 2)
        );
    });
}

#[test]
fn contributor_portrait_progress_accepts_large_batches_and_rejects_regressions() {
    runtime().block_on(async {
        let state = state(|job, _| {
            let JobRequest::Fetch(fetch) = job else {
                panic!("expected a portrait fetch");
            };
            assert!(fetch.portraits);
            fetch.credit_progress.report(0, 2, 0);
            fetch.credit_progress.report(1, 2, 0);
            fetch.credit_progress.report_portraits(0, 20_000, 0);
            fetch.credit_progress.report_portraits(19_999, 20_000, 2);
            fetch.credit_progress.report_portraits(19_998, 20_000, 2);
            fetch.credit_progress.report_portraits(20_001, 20_000, 2);
            fetch.credit_progress.report(2, 2, 0);
            Ok(JobOutput::default())
        });
        let response = fetch_route(
            State(state.clone()),
            request(
                "POST",
                "/api/admin/v1/fetch",
                r#"{"musicbrainz":true,"portraits":true}"#,
            ),
        )
        .await
        .unwrap_or_else(|_| panic!("accepted portrait fetch"));
        let id = accepted_id(response).await;
        wait_for_jobs(&state).await;
        let task = state.jobs.get(id).unwrap_or_else(|_| panic!("task status"));
        assert_eq!(task.status, Status::Completed);
        let progress = task.progress.expect("numeric portrait progress");
        assert_eq!(progress.phase, "portraits");
        assert_eq!(
            (progress.done, progress.total, progress.failed),
            (19_999, 20_000, 2)
        );
    });
}

#[test]
fn an_empty_json_scan_object_starts_an_asynchronous_watched_root_scan() {
    runtime().block_on(async {
        let state = state(|job, _| {
            let JobRequest::Scan(scan) = job else {
                panic!("expected scan")
            };
            assert!(scan.folders.is_empty());
            assert!(!scan.replace);
            Ok(JobOutput::default())
        });
        let response = scan_route(
            State(state.clone()),
            request("POST", "/api/admin/v1/scan", "{}"),
        )
        .await
        .unwrap_or_else(|_| panic!("async watched scan"));
        let id = accepted_id(response).await;
        wait_for_jobs(&state).await;
        assert_eq!(
            state
                .jobs
                .get(id)
                .unwrap_or_else(|_| panic!("task status"))
                .status,
            Status::Completed
        );
    });
}

#[test]
fn m2_runtime_audit_completed_jobs_report_the_new_cold_sqlite_publication_date() {
    runtime().block_on(async {
        for sqlite in [false, true] {
            let mut fixture = crate::accounts_test_support::Fixture::new();
            let mut changed = fixture.0.catalog.read().await.as_ref().unwrap().clone();
            changed.scanned_at += 1;
            let expected = changed.scanned_at;
            if sqlite {
                let _lock = crate::StoreLock::acquire(&fixture.0.data_dir).unwrap();
                store::sqlite::migrate(&fixture.0.data_dir).unwrap();
                *fixture.0.sqlite_scan.write().await = Some(expected - 1);
                *fixture.0.catalog.write().await = None;
            }
            let path = store::catalog_path(&fixture.0.data_dir);
            *fixture.0.loaded_stamp.write().await = crate::runtime::storage_stamp(&path);
            let data = fixture.0.data_dir.clone();
            let admin = fixture.0.admin.as_mut().unwrap();
            admin.token = TOKEN.into();
            admin.job = Arc::new(move |request, _| {
                assert!(matches!(request, JobRequest::Fetch(_)));
                let _lock = crate::StoreLock::acquire(&data).map_err(|error| error.to_string())?;
                store::save_catalog_only(&changed, &store::catalog_path(&data))
                    .map_err(|error| error.to_string())?;
                Ok(JobOutput {
                    stdout: "published catalogue\n".into(),
                    ..Default::default()
                })
            });
            let mut events = fixture.0.events.subscribe();
            let accepted = fetch_route(
                State(fixture.0.clone()),
                request("POST", "/api/admin/v1/fetch", "{}"),
            )
            .await
            .unwrap();
            let task_id = accepted_id(accepted).await;
            tokio::time::timeout(Duration::from_secs(3), wait_for_jobs(&fixture.0))
                .await
                .unwrap();
            let mut published = false;
            let completed = tokio::time::timeout(Duration::from_secs(2), async {
                loop {
                    match events.recv().await.unwrap() {
                        CatalogEvent::CatalogChanged { scanned_at } => {
                            assert_eq!(scanned_at, Some(expected));
                            published = true;
                        }
                        CatalogEvent::TaskCompleted {
                            task_id: id,
                            scanned_at,
                            ..
                        } if id == task_id => break scanned_at,
                        CatalogEvent::TaskFailed { .. } | CatalogEvent::Error { .. } => {
                            panic!("a successful publication must not report failure")
                        }
                        _ => {}
                    }
                }
            })
            .await
            .unwrap();
            assert!(
                published,
                "the catalogue is published before job completion"
            );
            assert_eq!(completed, Some(expected), "sqlite={sqlite}");
            let task = fixture.0.jobs.get(task_id).unwrap();
            assert_eq!(task.status, Status::Completed);
            assert_eq!(task.result.unwrap().stdout, "published catalogue\n");
            let library = crate::catalog::library(State(fixture.0.clone()))
                .await
                .unwrap();
            assert_eq!(
                serde_json::to_value(library.0).unwrap()["scanned_at"],
                expected
            );
            if sqlite {
                assert!(fixture.0.catalog.read().await.is_none());
            }
        }
    });
}

#[test]
fn asynchronous_jobs_announce_running_and_refreshing_activity() {
    runtime().block_on(async {
        let state = state(|_, _| Ok(JobOutput::default()));
        let mut events = state.events.subscribe();
        let response = fetch_route(
            State(state.clone()),
            request("POST", "/api/admin/v1/fetch", "{}"),
        )
        .await
        .unwrap_or_else(|_| panic!("accepted fetch"));
        let task_id = accepted_id(response).await;
        wait_for_jobs(&state).await;

        assert!(matches!(
            events.try_recv().unwrap(),
            CatalogEvent::TaskStarted {
                task_id: id,
                task_kind: "identification",
            } if id == task_id
        ));
        for phase in ["running", "refreshing"] {
            assert!(matches!(
                events.try_recv().unwrap(),
                CatalogEvent::TaskProgress {
                    task_id: id,
                    task_kind: "identification",
                    phase: actual,
                    done: 0,
                    total: 0,
                } if id == task_id && actual == phase
            ));
        }
        // Worker completion precedes publishing the final activity event.
        let completed = tokio::time::timeout(Duration::from_secs(2), events.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            completed,
            CatalogEvent::TaskCompleted {
                task_id: id,
                task_kind: "identification",
                ..
            } if id == task_id
        ));
    });
}

#[test]
fn cancellation_is_refused_once_the_worker_enters_catalogue_publication() {
    runtime().block_on(async {
        let state = state(|_, _| Ok(JobOutput::default()));
        let reload = state.reload_gate.lock().await;
        let mut events = state.events.subscribe();
        let response = fetch_route(State(state.clone()), request("POST", "/api/admin/v1/fetch", "{}")).await.unwrap();
        let id = accepted_id(response).await;
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                if matches!(events.recv().await.unwrap(), CatalogEvent::TaskProgress { task_id, phase: "refreshing", .. } if task_id == id) {
                    break;
                }
            }
        }).await.unwrap();
        let uri = format!("/api/admin/v1/tasks/{id}/cancel");
        let denied = cancel_route(State(state.clone()), Path(id.to_string()), request("POST", &uri, Body::empty())).await.err().unwrap();
        assert_eq!(denied.status, StatusCode::CONFLICT);
        assert_eq!(denied.code, "task_not_cancellable");
        assert!(!state.jobs.get(id).unwrap().cancel_requested);
        drop(reload);
        wait_for_jobs(&state).await;
        assert_eq!(state.jobs.get(id).unwrap().status, Status::Completed);
    });
}

#[test]
fn dropping_the_http_response_does_not_cancel_accepted_work() {
    runtime().block_on(async {
        let released = Arc::new(AtomicBool::new(false));
        let proceed = released.clone();
        let state = state(move |_, _| {
            while !proceed.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(5));
            }
            Ok(JobOutput {
                stdout: "completed independently".into(),
                ..Default::default()
            })
        });
        let response = fetch_route(
            State(state.clone()),
            request("POST", "/api/admin/v1/fetch", "{}"),
        )
        .await
        .unwrap_or_else(|_| panic!("accepted fetch"));
        drop(response);
        released.store(true, Ordering::Release);
        tokio::time::timeout(Duration::from_secs(2), wait_for_jobs(&state))
            .await
            .unwrap();
        let task = state
            .jobs
            .get(1)
            .unwrap_or_else(|_| panic!("retained task"));
        assert_eq!(task.status, Status::Completed);
        assert_eq!(task.result.unwrap().stdout, "completed independently");
    });
}

#[test]
fn authenticated_cancellation_is_visible_until_a_terminal_result() {
    runtime().block_on(async {
        let state = state(move |_, cancelled| {
            while !cancelled.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(5));
            }
            Ok(JobOutput {
                exit_code: 130,
                stdout: "previous answers remain saved".into(),
                ..Default::default()
            })
        });
        let response = fetch_route(
            State(state.clone()),
            request("POST", "/api/admin/v1/fetch", "{}"),
        )
        .await
        .unwrap_or_else(|_| panic!("accepted fetch"));
        let id = accepted_id(response).await;
        let response = cancel_route(
            State(state.clone()),
            Path(id.to_string()),
            request("POST", &format!("/api/admin/v1/tasks/{id}/cancel"), ""),
        )
        .await
        .unwrap_or_else(|_| panic!("cancellable task"));
        assert_eq!(response.status(), StatusCode::ACCEPTED);
        tokio::time::timeout(Duration::from_secs(2), wait_for_jobs(&state))
            .await
            .unwrap();
        let Json(task) = task_route(
            State(state.clone()),
            Path(id.to_string()),
            request("GET", &format!("/api/admin/v1/tasks/{id}"), ""),
        )
        .await
        .unwrap_or_else(|_| panic!("task status"));
        assert_eq!(task.status, Status::Cancelled);
        assert!(task.cancel_requested);
        assert_eq!(task.result.unwrap().exit_code, 130);
        let error = cancel_route(
            State(state),
            Path(id.to_string()),
            request("POST", "/api/admin/v1/tasks/1/cancel", ""),
        )
        .await
        .err()
        .unwrap();
        assert_eq!(error.status, StatusCode::CONFLICT);
    });
}

#[test]
fn callback_failure_and_panic_finish_the_task_and_release_capacity() {
    runtime().block_on(async {
        let state = state(|request, _| match request {
            JobRequest::Scan(_)
            | JobRequest::Analyze(_)
            | JobRequest::Fingerprint(_)
            | JobRequest::Spectrum(_)
            | JobRequest::Generate(_)
            | JobRequest::Check(_) => Err("mock failure".into()),
            JobRequest::Fetch(_) => panic!("mock worker panic"),
        });
        let mut events = state.events.subscribe();
        let _ = enqueue(state.clone(), JobRequest::Scan(ScanRequest::default()))
            .unwrap_or_else(|_| panic!("queued"));
        let _ = enqueue(state.clone(), JobRequest::Fetch(FetchRequest::default()))
            .unwrap_or_else(|_| panic!("queued"));
        tokio::time::timeout(Duration::from_secs(2), wait_for_jobs(&state))
            .await
            .unwrap();
        for id in [1, 2] {
            assert_eq!(
                state
                    .jobs
                    .get(id)
                    .unwrap_or_else(|_| panic!("failed task"))
                    .status,
                Status::Failed
            );
        }
        assert_eq!(
            state
                .jobs
                .get(1)
                .unwrap_or_else(|_| panic!("failure detail"))
                .error
                .unwrap()
                .message,
            "mock failure"
        );
        let mut failures = 0;
        while failures < 2 {
            if let CatalogEvent::TaskFailed { message, .. } =
                tokio::time::timeout(Duration::from_secs(1), events.recv())
                    .await
                    .unwrap()
                    .unwrap()
            {
                assert!(!message.contains("mock failure"));
                assert!(!message.contains("mock worker panic"));
                failures += 1;
            }
        }
        assert_eq!(state.jobs.data.lock().unwrap().active, 0);
    });
}

#[test]
fn task_capacity_and_retention_are_bounded_and_running_tasks_are_kept() {
    let registry = JobRegistry::default();
    for id in 1..=MAX_ACTIVE as u64 {
        registry
            .insert(id, "scan")
            .unwrap_or_else(|_| panic!("available capacity"));
    }
    assert_eq!(
        registry.insert(100, "scan").err().unwrap().status,
        StatusCode::SERVICE_UNAVAILABLE
    );
    for id in 2..=MAX_ACTIVE as u64 {
        registry
            .finish(id, Ok(JobOutput::default()), false, |_| {})
            .unwrap_or_else(|_| panic!("finished"));
    }
    for id in (MAX_ACTIVE + 1) as u64..=100 {
        registry
            .insert(id, "scan")
            .unwrap_or_else(|_| panic!("available capacity"));
        registry
            .finish(id, Ok(JobOutput::default()), false, |_| {})
            .unwrap_or_else(|_| panic!("finished"));
    }
    assert_eq!(registry.data.lock().unwrap().tasks.len(), MAX_RETAINED);
    assert_eq!(
        registry
            .get(1)
            .unwrap_or_else(|_| panic!("running task retained"))
            .status,
        Status::Queued
    );
    assert_eq!(registry.get(2).err().unwrap().code, "task_not_found");
    registry
        .finish(
            1,
            Ok(JobOutput {
                stdout: "é".repeat(MAX_OUTPUT),
                ..Default::default()
            }),
            false,
            |_| {},
        )
        .unwrap_or_else(|_| panic!("bounded output"));
    let output = registry
        .get(1)
        .unwrap_or_else(|_| panic!("result"))
        .result
        .unwrap();
    assert!(output.stdout.len() <= MAX_OUTPUT);
    assert!(output.output_truncated);
}

fn http_request(
    address: std::net::SocketAddr,
    method: &str,
    path: &str,
    body: &str,
    authenticated: bool,
) -> (u16, serde_json::Value) {
    let mut stream = std::net::TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let auth = if authenticated {
        format!("Authorization: Bearer {TOKEN}\r\n")
    } else {
        String::new()
    };
    write!(stream, "{method} {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\nContent-Length: {}\r\n{auth}\r\n{body}", body.len()).unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let (header, body) = response.split_once("\r\n\r\n").unwrap();
    let status = header.split_whitespace().nth(1).unwrap().parse().unwrap();
    (status, serde_json::from_str(body).unwrap())
}

#[test]
fn job_routes_are_opt_in_and_round_trip_through_the_http_router() {
    runtime().block_on(async {
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(
            axum::serve(
                listener,
                crate::router(crate::test_support::sample_state(), address),
            )
            .into_future(),
        );
        for (method, path, payload) in [
            ("POST", "/api/admin/v1/fetch", "{}"),
            ("GET", "/api/admin/v1/tasks/1", ""),
            ("POST", "/api/admin/v1/tasks/1/cancel", ""),
        ] {
            let (status, body) = http_request(address, method, path, payload, true);
            assert_eq!(status, 404);
            assert_eq!(body["error"]["code"], "not_found");
        }
        server.abort();
        let state = state(|_, _| {
            Ok(JobOutput {
                stdout: "dry-run result".into(),
                ..Default::default()
            })
        });
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(
            axum::serve(listener, crate::router(state.clone(), address)).into_future(),
        );
        for path in ["/api/admin/v1/scan", "/api/admin/v1/fetch"] {
            let (status, _) = http_request(address, "POST", path, "{}", false);
            assert_eq!(status, 401);
            let (status, body) = http_request(address, "POST", path, "{}", true);
            assert_eq!(status, 202);
            let status_url = body["status_url"].as_str().unwrap();
            wait_for_jobs(&state).await;
            assert_eq!(http_request(address, "GET", status_url, "", false).0, 401);
            let (status, result) = http_request(address, "GET", status_url, "", true);
            assert_eq!(status, 200);
            assert_eq!(result["status"], "completed");
            assert_eq!(result["result"]["stdout"], "dry-run result");
        }
        server.abort();
    });
}

#[test]
fn media_jobs_resolve_catalog_references_and_refuse_arbitrary_paths() {
    runtime().block_on(async {
        let state = state(|_, _| Ok(JobOutput::default()));
        for body in [
            r#"{"release":"/music/album"}"#,
            r#"{"release":"../private","threads":99}"#,
            r#"{"release":"invalid","path":"/private"}"#,
        ] {
            let response = media_route(
                State(state.clone()),
                request("POST", "/api/admin/v1/analyze", body),
                false,
            )
            .await;
            assert!(response.is_err());
        }
        let media = MediaJobRequest {
            drawing: None,
            track: None,
            targets: vec!["/music/album".into()],
            force: false,
            threads: Some(65),
        };
        assert!(JobRequest::Analyze(media.clone()).validate().is_err());
        assert!(JobRequest::Spectrum(media).validate().is_err());
    });
}

#[test]
fn explicit_service_keys_reach_the_trusted_worker_without_entering_task_metadata() {
    runtime().block_on(async {
        let (sent, received) = std::sync::mpsc::channel();
        let state = state(move |request, _| {
            let JobRequest::Fetch(fetch) = request else {
                panic!("expected fetch")
            };
            let keys = fetch.service_keys.unwrap();
            sent.send(keys.fanarttv).unwrap();
            Ok(JobOutput::default())
        });
        let reply = fetch_route(
            State(state.clone()),
            request(
                "POST",
                "/api/admin/v1/fetch",
                r#"{"dry_run":true,"service_keys":{"fanarttv":"fictional-test-key"}}"#,
            ),
        )
        .await
        .unwrap();
        let bytes = to_bytes(reply.into_body(), MAX_BODY).await.unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("fictional-test-key"));
        assert_eq!(
            received.recv_timeout(Duration::from_secs(2)).unwrap(),
            Some("fictional-test-key".into())
        );
        for payload in [
            r#"{"service_keys":{"fanarttv":""}}"#,
            r#"{"service_keys":{"acoustid":"unsafe\nvalue"}}"#,
            r#"{"service_keys":{"AEDE_ADMIN_TOKEN":"injection"}}"#,
        ] {
            assert_eq!(
                fetch_route(
                    State(state.clone()),
                    request("POST", "/api/admin/v1/fetch", payload)
                )
                .await
                .unwrap_err()
                .status,
                StatusCode::BAD_REQUEST
            );
        }
    });
}

#[test]
fn track_lyrics_acquisition_passes_only_the_validated_file_to_the_existing_fetch_worker() {
    runtime().block_on(async {
        let mut fixture = crate::accounts_test_support::Fixture::new();
        let track = crate::playback_test_support::install_wav(&fixture, 8000).await;
        let original = std::fs::read(&track.path).unwrap();
        let (sent, received) = std::sync::mpsc::channel();
        let admin = fixture.0.admin.as_mut().unwrap();
        admin.token = TOKEN.into();
        admin.job = Arc::new(move |job, _| {
            if let JobRequest::Fetch(fetch) = &job {
                fetch.credit_progress.report(1, 1, 0);
            }
            sent.send(job).unwrap();
            Ok(JobOutput::default())
        });
        let body = serde_json::json!({"track":track.reference}).to_string();
        let reply = lyrics_route(
            State(fixture.0.clone()),
            request("POST", "/api/admin/v1/lyrics", body),
        )
        .await
        .unwrap();
        let id = accepted_id(reply).await;
        let job = received.recv_timeout(Duration::from_secs(3)).unwrap();
        let JobRequest::Fetch(fetch) = job else {
            panic!("expected fetch")
        };
        assert!(fetch.lyrics && fetch.yes);
        assert_eq!(fetch.lyrics_choice, Some(0));
        assert_eq!(
            fetch.lyrics_track.as_deref(),
            Some(track.reference.as_str())
        );
        assert!(!fetch.covers && !fetch.images && !fetch.full && !fetch.identify);
        assert_eq!(
            fetch.targets,
            vec![track.path.to_string_lossy().into_owned()]
        );
        assert_eq!(std::fs::read(&track.path).unwrap(), original);
        wait_for_jobs(&fixture.0).await;
        let task = fixture.0.jobs.get(id).unwrap();
        assert_eq!(task.reference.as_deref(), Some(track.reference.as_str()));
        let progress = task.progress.unwrap();
        assert_eq!(
            (progress.phase, progress.done, progress.total),
            ("enrichment", 1, 1)
        );
        let invalid = lyrics_route(
            State(fixture.0.clone()),
            request(
                "POST",
                "/api/admin/v1/lyrics",
                r#"{"track":"artist:ac/dc"}"#,
            ),
        )
        .await
        .unwrap_err();
        assert_eq!(invalid.status, StatusCode::BAD_REQUEST);
        for candidate in [0, 9_007_199_254_740_992_u64] {
            let body = serde_json::json!({"track":track.reference, "candidate_id":candidate});
            assert_eq!(
                lyrics_route(
                    State(fixture.0.clone()),
                    request("POST", "/api/admin/v1/lyrics", body.to_string())
                )
                .await
                .unwrap_err()
                .status,
                StatusCode::BAD_REQUEST,
            );
        }
    });
}

#[test]
fn retained_tasks_can_be_recovered_after_client_reconnection_but_require_admin() {
    runtime().block_on(async {
        let state = state(|_, _| unreachable!());
        state.jobs.insert(71, "identification").unwrap();
        let jobs = task_list_route(
            State(state.clone()),
            request("GET", "/api/admin/v1/tasks", Body::empty()),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].task_id, 71);
        assert!(matches!(jobs[0].status, Status::Queued));
        let anonymous = Request::builder()
            .uri("/api/admin/v1/tasks")
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            task_list_route(State(state), anonymous)
                .await
                .err()
                .unwrap()
                .status,
            StatusCode::UNAUTHORIZED
        );
    });
}

#[test]
fn whole_library_generation_excludes_parallel_jobs_until_confirmed_completion() {
    let registry = JobRegistry::default();
    registry.insert(1, "library_generation").unwrap();
    assert!(registry.insert(2, "library_generation").is_err());
    assert!(registry.insert(3, "analysis").is_err());
    registry.running(1).unwrap();
    registry
        .finish(1, Ok(JobOutput::default()), false, |_| {})
        .unwrap();
    registry.insert(4, "analysis").unwrap();
    assert!(registry.insert(5, "library_generation").is_err());
}

async fn compatibility_scan_fixture() -> crate::accounts_test_support::Fixture {
    let fixture = crate::accounts_test_support::Fixture::new();
    let mut guard = fixture.0.catalog.write().await;
    let catalog = guard.as_mut().unwrap();
    catalog.roots = vec![
        fixture
            .0
            .data_dir
            .join("fictional-library")
            .to_string_lossy()
            .into_owned(),
    ];
    store::save_catalog_only(catalog, &store::catalog_path(&fixture.0.data_dir)).unwrap();
    drop(guard);
    fixture
}

#[test]
fn whole_library_generation_excludes_bodyless_scan_until_completion_over_http() {
    use crate::accounts_test_support::{http, login};

    runtime().block_on(async {
        let mut fixture = compatibility_scan_fixture().await;
        let (started, received) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel();
        let released = Mutex::new(released);
        let scan_calls = Arc::new(AtomicUsize::new(0));
        let calls = scan_calls.clone();
        let admin = fixture.0.admin.as_mut().unwrap();
        admin.job = Arc::new(move |job, _| {
            assert!(matches!(job, JobRequest::Generate(_)));
            started.send(()).unwrap();
            released
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(10))
                .unwrap();
            Ok(JobOutput::default())
        });
        admin.scan = Arc::new(move |_| {
            calls.fetch_add(1, Ordering::Relaxed);
            Ok(())
        });
        let (address, server) = crate::test_support::start_server(fixture.0.clone()).await;
        let token = login(address, "operator");
        let accepted = http(
            address,
            "POST",
            "/api/admin/v1/generate",
            Some(&token),
            r#"{"steps":["analyze"]}"#,
        );
        assert_eq!(accepted.0, 202, "{}", accepted.1);
        received.recv_timeout(Duration::from_secs(3)).unwrap();
        let refused = http(address, "POST", "/api/admin/v1/scan", Some(&token), "");
        let calls_before_completion = scan_calls.load(Ordering::Relaxed);
        release.send(()).unwrap();
        wait_for_jobs(&fixture.0).await;
        let completed = http(address, "POST", "/api/admin/v1/scan", Some(&token), "");
        let tasks = http(address, "GET", "/api/admin/v1/tasks", Some(&token), "");
        server.abort();

        assert_eq!(refused.0, 409, "{}", refused.1);
        assert_eq!(refused.1["error"]["code"], "generation_task_active");
        assert_eq!(calls_before_completion, 0);
        assert_eq!(completed.0, 200, "{}", completed.1);
        assert_eq!(completed.1["status"], "completed");
        assert_eq!(completed.1["files"], 1);
        assert!(completed.1["scanned_at"].is_u64());
        assert_eq!(scan_calls.load(Ordering::Relaxed), 1);
        assert_eq!(tasks.0, 200);
        assert_eq!(tasks.1.as_array().unwrap().len(), 1);
        assert_eq!(tasks.1[0]["task_id"], accepted.1["task_id"]);
    });
}

#[test]
fn bodyless_scan_excludes_whole_library_generation_until_completion_over_http() {
    use crate::accounts_test_support::{http, login};

    runtime().block_on(async {
        let mut fixture = compatibility_scan_fixture().await;
        let (started, received) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel();
        let released = Mutex::new(released);
        let job_calls = Arc::new(AtomicUsize::new(0));
        let calls = job_calls.clone();
        let admin = fixture.0.admin.as_mut().unwrap();
        admin.scan = Arc::new(move |_| {
            started.send(()).unwrap();
            released
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(10))
                .unwrap();
            Ok(())
        });
        admin.job = Arc::new(move |job, _| {
            assert!(matches!(job, JobRequest::Generate(_)));
            calls.fetch_add(1, Ordering::Relaxed);
            Ok(JobOutput::default())
        });
        let (address, server) = crate::test_support::start_server(fixture.0.clone()).await;
        let token = login(address, "operator");
        let scan_token = token.clone();
        let scan_waiter = tokio::task::spawn_blocking(move || {
            http(address, "POST", "/api/admin/v1/scan", Some(&scan_token), "")
        });
        received.recv_timeout(Duration::from_secs(3)).unwrap();
        let refused = http(
            address,
            "POST",
            "/api/admin/v1/generate",
            Some(&token),
            r#"{"steps":["analyze"]}"#,
        );
        release.send(()).unwrap();
        let completed = scan_waiter.await.unwrap();
        wait_for_jobs(&fixture.0).await;
        let calls_before_readmission = job_calls.load(Ordering::Relaxed);
        let accepted = http(
            address,
            "POST",
            "/api/admin/v1/generate",
            Some(&token),
            r#"{"steps":["analyze"]}"#,
        );
        wait_for_jobs(&fixture.0).await;
        server.abort();

        assert_eq!(refused.0, 409, "{}", refused.1);
        assert_eq!(refused.1["error"]["code"], "generation_task_active");
        assert_eq!(calls_before_readmission, 0);
        assert_eq!(completed.0, 200, "{}", completed.1);
        assert_eq!(completed.1["status"], "completed");
        assert_eq!(accepted.0, 202, "{}", accepted.1);
        assert_eq!(job_calls.load(Ordering::Relaxed), 1);
    });
}

#[test]
fn aborted_bodyless_scan_waiter_keeps_generation_exclusion_until_worker_stops() {
    runtime().block_on(async {
        for fails in [false, true] {
            let mut fixture = compatibility_scan_fixture().await;
            let (started, received) = std::sync::mpsc::channel();
            let (release, released) = std::sync::mpsc::channel();
            let released = Mutex::new(released);
            let admin = fixture.0.admin.as_mut().unwrap();
            admin.token = TOKEN.into();
            admin.scan = Arc::new(move |_| {
                started.send(()).unwrap();
                released
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(10))
                    .unwrap();
                if fails {
                    Err("deliberate scan failure".into())
                } else {
                    Ok(())
                }
            });
            let state = fixture.0.clone();
            let waiter = tokio::spawn(scan_route(
                State(state.clone()),
                request("POST", "/api/admin/v1/scan", Body::empty()),
            ));
            received.recv_timeout(Duration::from_secs(3)).unwrap();
            waiter.abort();
            assert!(waiter.await.unwrap_err().is_cancelled());
            let refused = state.jobs.insert(91, "library_generation").err();
            // Release all work before assertions, including the baseline's
            // incorrectly admitted generation reservation.
            if refused.is_none() {
                state
                    .jobs
                    .finish(91, Ok(JobOutput::default()), false, |_| {})
                    .unwrap();
            }
            release.send(()).unwrap();
            tokio::time::timeout(Duration::from_secs(3), async {
                while state.scan_activity.is_running() {
                    tokio::task::yield_now().await;
                }
                wait_for_jobs(&state).await;
            })
            .await
            .unwrap();
            state.jobs.insert(92, "library_generation").unwrap();
            state
                .jobs
                .finish(92, Ok(JobOutput::default()), false, |_| {})
                .unwrap();

            let refused = refused.expect("the cancelled waiter cannot release its active worker");
            assert_eq!(refused.status, StatusCode::CONFLICT);
            assert_eq!(refused.code, "generation_task_active");
        }
    });
}

#[test]
fn bodyless_scan_errors_release_generation_exclusion() {
    runtime().block_on(async {
        for failure in ["store_busy", "scan_failed", "store_error", "panic"] {
            let mut fixture = compatibility_scan_fixture().await;
            let admin = fixture.0.admin.as_mut().unwrap();
            admin.token = TOKEN.into();
            admin.scan = Arc::new(move |_| match failure {
                "scan_failed" => Err("deliberate scan failure".into()),
                "panic" => panic!("deliberate scan worker panic"),
                _ => Ok(()),
            });
            let held_store = (failure == "store_busy")
                .then(|| aede_core::store_lock::StoreLock::acquire(&fixture.0.data_dir).unwrap());
            if failure == "store_error" {
                std::fs::write(store::catalog_path(&fixture.0.data_dir), "invalid catalog")
                    .unwrap();
            }
            let refused = scan_route(
                State(fixture.0.clone()),
                request("POST", "/api/admin/v1/scan", Body::empty()),
            )
            .await
            .unwrap_err();
            drop(held_store);
            assert_eq!(
                refused.code,
                if failure == "panic" {
                    "scan_failed"
                } else {
                    failure
                }
            );
            fixture.0.jobs.insert(91, "library_generation").unwrap();
            fixture
                .0
                .jobs
                .finish(91, Ok(JobOutput::default()), false, |_| {})
                .unwrap();
        }
    });
}

#[test]
fn generation_route_accepts_only_fixed_nonempty_distinct_stages() {
    runtime().block_on(async {
        let state = state(|request, _| {
            assert!(matches!(request, JobRequest::Generate(_)));
            Ok(JobOutput::default())
        });
        state.catalog.try_write().unwrap().as_mut().unwrap().roots = vec![
            std::env::temp_dir()
                .join("fictional-library")
                .to_string_lossy()
                .into_owned(),
        ];
        for body in [
            r#"{"steps":[]}"#,
            r#"{"steps":["analyze","analyze"]}"#,
            r#"{"steps":["shell"]}"#,
            r#"{"steps":["m3u"],"m3u_scope":"elsewhere"}"#,
            r#"{"steps":["lyrics"],"m3u_scope":"artist"}"#,
            r#"{"steps":["m3u"],"targets":["/other"]}"#,
        ] {
            assert!(
                generation_route(
                    State(state.clone()),
                    request("POST", "/api/admin/v1/generate", body)
                )
                .await
                .is_err()
            );
        }
        let response = generation_route(
            State(state.clone()),
            request(
                "POST",
                "/api/admin/v1/generate",
                r#"{"steps":["analyze","spectrum","m3u"]}"#,
            ),
        )
        .await
        .unwrap();
        assert_eq!(response.status(), StatusCode::ACCEPTED);
        wait_for_jobs(&state).await;
    });
}

#[test]
fn album_decode_job_uses_only_catalog_track_files_and_refuses_extra_options() {
    runtime().block_on(async {
        let (sent, received) = std::sync::mpsc::channel();
        let state = state(move |job, _| {
            sent.send(job).unwrap();
            Ok(JobOutput::default())
        });
        let (reference, expected) = {
            let mut guard = state.catalog.write().await;
            let catalog = guard.as_mut().unwrap();
            catalog.files.push(aede_core::model::AudioFile {
                id: 1,
                ..catalog.files[0].clone()
            });
            catalog.tracks.push(aede_core::model::Track {
                id: 1,
                file_id: 1,
                ..catalog.tracks[0].clone()
            });
            catalog.releases[0].track_ids = vec![1, 0];
            for file in &mut catalog.files {
                file.path = std::env::temp_dir()
                    .join(format!("aede-decode-fixture-{}.flac", file.id))
                    .to_string_lossy()
                    .into_owned();
            }
            let release = &catalog.releases[0];
            let expected: Vec<_> = catalog.files.iter().map(|file| file.path.clone()).collect();
            (
                aede_core::user::EntityRef::of(
                    catalog,
                    aede_core::model::EntityKind::Release,
                    release.id,
                )
                .unwrap()
                .to_token(),
                expected,
            )
        };
        let denied = Request::builder()
            .method("POST")
            .uri("/api/admin/v1/check")
            .body(Body::from("{}"))
            .unwrap();
        assert!(check_route(State(state.clone()), denied).await.is_err());
        let body = serde_json::json!({"release":reference}).to_string();
        assert!(
            check_route(
                State(state.clone()),
                request("POST", "/api/admin/v1/check", body)
            )
            .await
            .is_ok()
        );
        let JobRequest::Check(files) = received.recv_timeout(Duration::from_secs(2)).unwrap()
        else {
            panic!("exact check expected")
        };
        assert_eq!(files.files, expected);
        for body in [
            r#"{"release":"../private"}"#,
            r#"{"release":"release:x","path":"/private"}"#,
        ] {
            assert!(
                check_route(
                    State(state.clone()),
                    request("POST", "/api/admin/v1/check", body)
                )
                .await
                .is_err()
            );
        }
        assert!(JobRequest::Check(vec![].into()).validate().is_err());
        assert!(
            JobRequest::Check(vec!["relative.flac".into()].into())
                .validate()
                .is_err()
        );
    });
}

#[test]
fn live_album_verdict_is_readable_only_through_admin_task_while_next_file_is_blocked() {
    runtime().block_on(async {
        let (sent, received) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel();
        let released = Mutex::new(released);
        let state = state(move |request, _| {
            let JobRequest::Check(check) = request else { return Err("expected check".into()); };
            let make = |paths: &[String]| JobOutput {
                stdout: serde_json::json!({"version":1,"files":paths.iter().map(|path| serde_json::json!({"path":path,"status":"ok","verifier":"Rust"})).collect::<Vec<_>>()} ).to_string(),
                ..Default::default()
            };
            check.report(make(&check.files[..1]));
            sent.send(()).unwrap();
            released.lock().unwrap().recv_timeout(Duration::from_secs(5)).unwrap();
            Ok(make(&check.files))
        });
        let first = std::env::temp_dir().join("first-progress.flac").to_string_lossy().into_owned();
        let second = std::env::temp_dir().join("second-progress.flac").to_string_lossy().into_owned();
        assert!(enqueue(state.clone(), JobRequest::Check(vec![first.clone(), second].into())).is_ok());
        received.recv_timeout(Duration::from_secs(5)).unwrap();
        let id = state.jobs.data.lock().unwrap().tasks.keys().next().copied().unwrap();
        let unauthorized = Request::builder().uri(format!("/api/admin/v1/tasks/{id}")).body(Body::empty()).unwrap();
        assert!(task_route(State(state.clone()), Path(id.to_string()), unauthorized).await.is_err());
        let Json(task) = task_route(State(state.clone()), Path(id.to_string()), request("GET", &format!("/api/admin/v1/tasks/{id}"), Body::empty())).await.unwrap();
        assert_eq!(task.status, Status::Running);
        assert!(task.result.is_none());
        let partial: serde_json::Value = serde_json::from_str(&task.partial_result.unwrap().stdout).unwrap();
        assert_eq!(partial["files"].as_array().unwrap().len(), 1);
        assert_eq!(partial["files"][0]["path"], first);
        release.send(()).unwrap();
        wait_for_jobs(&state).await;
        let complete = state.jobs.get(id).unwrap();
        assert_eq!(complete.status, Status::Completed);
        let report: serde_json::Value = serde_json::from_str(&complete.result.unwrap().stdout).unwrap();
        assert_eq!(report["files"].as_array().unwrap().len(), 2);
    });
}

#[test]
fn cancelling_a_live_check_retains_only_finished_files_and_refuses_late_publication() {
    runtime().block_on(async {
        let (started, received) = std::sync::mpsc::channel();
        let state = state(move |job, cancelled| {
            let JobRequest::Check(check) = job else { return Err("check expected".into()); };
            check.report(JobOutput {
                stdout: serde_json::json!({"version":1,"files":[{"path":check.files[0],"status":"ok","verifier":"Rust"}]}).to_string(),
                ..Default::default()
            });
            started.send(check.clone()).unwrap();
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while !cancelled.load(Ordering::Acquire) {
                if std::time::Instant::now() > deadline { return Err("test cancellation timeout".into()); }
                std::thread::sleep(Duration::from_millis(1));
            }
            Ok(JobOutput { exit_code:130, stdout:"{\"version\":1,\"files\":[\n".into(), ..Default::default() })
        });
        let paths: Vec<_> = ["cancel-first.flac","cancel-second.flac"].map(|name| std::env::temp_dir().join(name).to_string_lossy().into_owned()).into();
        let response = enqueue(state.clone(), JobRequest::Check(paths.clone().into())).unwrap();
        let id = accepted_id(response).await;
        let retained = received.recv_timeout(Duration::from_secs(5)).unwrap();
        let url = format!("/api/admin/v1/tasks/{id}/cancel");
        let denied = Request::builder().method("POST").uri(&url).body(Body::empty()).unwrap();
        assert!(cancel_route(State(state.clone()), Path(id.to_string()), denied).await.is_err());
        assert!(cancel_route(State(state.clone()), Path(id.to_string()), request("POST", &url, Body::empty())).await.is_ok());
        wait_for_jobs(&state).await;
        let before = state.jobs.get(id).unwrap();
        assert_eq!(before.status, Status::Cancelled);
        assert_eq!(before.result.as_ref().unwrap().exit_code, 130);
        let partial = before.partial_result.as_ref().unwrap();
        let report: serde_json::Value = serde_json::from_str(&partial.stdout).unwrap();
        assert_eq!(report["files"].as_array().unwrap().len(), 1);
        assert_eq!(report["files"][0]["path"], paths[0]);
        retained.report(JobOutput {stdout:serde_json::json!({"version":1,"files":paths.iter().map(|path|serde_json::json!({"path":path,"status":"ok","verifier":"Rust"})).collect::<Vec<_>>()}).to_string(), ..Default::default()});
        assert_eq!(state.jobs.get(id).unwrap().partial_result.unwrap().stdout, partial.stdout);
    });
}

#[test]
fn exact_artist_summaries_cannot_silently_expand_into_other_passes_or_name_scopes() {
    let valid = || FetchRequest {
        artist: Some("artist:example".into()),
        summaries: true,
        ..Default::default()
    };
    assert!(JobRequest::Fetch(valid()).validate().is_ok());
    let mut invalid = Vec::new();
    let mut row = valid();
    row.artist = Some("release:example".into());
    invalid.push(row);
    let mut row = valid();
    row.artist = Some("artist:".into());
    invalid.push(row);
    let mut row = valid();
    row.artist = Some("artist:example\0".into());
    invalid.push(row);
    let mut row = valid();
    row.targets = vec!["Example".into()];
    invalid.push(row);
    let mut row = valid();
    row.musicbrainz = true;
    invalid.push(row);
    let mut row = valid();
    row.covers = true;
    invalid.push(row);
    let mut row = valid();
    row.labels = true;
    invalid.push(row);
    let mut row = valid();
    row.summaries = false;
    invalid.push(row);
    for row in invalid {
        assert!(JobRequest::Fetch(row).validate().is_err());
    }
}

#[test]
fn album_decode_resume_skips_only_current_edition_files_without_saving_verdicts() {
    runtime().block_on(async {
        let (sent, received) = std::sync::mpsc::channel();
        let state = state(move |job, _| {
            sent.send(job).unwrap();
            Ok(JobOutput::default())
        });
        let (reference, paths) = {
            let mut guard = state.catalog.write().await;
            let catalog = guard.as_mut().unwrap();
            catalog.files[0].path = std::env::temp_dir()
                .join("aede-resume-check-01.flac")
                .to_string_lossy()
                .into_owned();
            let mut file = catalog.files[0].clone();
            file.id = 1;
            file.path = std::env::temp_dir()
                .join("aede-resume-check-02.flac")
                .to_string_lossy()
                .into_owned();
            catalog.files.push(file);
            let mut track = catalog.tracks[0].clone();
            track.id = 1;
            track.file_id = 1;
            catalog.tracks.push(track);
            catalog.releases[0].track_ids.push(1);
            (
                aede_core::user::EntityRef::of(catalog, aede_core::model::EntityKind::Release, 0)
                    .unwrap()
                    .to_token(),
                catalog
                    .files
                    .iter()
                    .map(|file| file.path.clone())
                    .collect::<Vec<_>>(),
            )
        };
        let body = serde_json::json!({"release":reference, "skip_files":[paths[0]]}).to_string();
        assert!(
            check_route(
                State(state.clone()),
                request("POST", "/api/admin/v1/check", body)
            )
            .await
            .is_ok()
        );
        let JobRequest::Check(check) = received.recv_timeout(Duration::from_secs(2)).unwrap()
        else {
            panic!("exact check expected")
        };
        assert_eq!(check.files, paths[1..]);
        for skip in [
            vec!["/foreign.flac".into()],
            vec![paths[0].clone(), paths[0].clone()],
            paths.clone(),
        ] {
            let body = serde_json::json!({"release":reference, "skip_files":skip}).to_string();
            assert!(
                check_route(
                    State(state.clone()),
                    request("POST", "/api/admin/v1/check", body)
                )
                .await
                .is_err()
            );
        }
        assert!(received.try_recv().is_err());
    });
}

#[test]
fn album_decode_resume_accepts_a_bounded_long_completed_file_list() {
    runtime().block_on(async {
        let (sent, received) = std::sync::mpsc::channel();
        let state = state(move |job, _| {
            sent.send(job).unwrap();
            Ok(JobOutput::default())
        });
        let (reference, paths) = {
            let mut guard = state.catalog.write().await;
            let catalog = guard.as_mut().unwrap();
            let original_file = catalog.files[0].clone();
            let original_track = catalog.tracks[0].clone();
            catalog.files.clear();
            catalog.tracks.clear();
            catalog.releases[0].track_ids.clear();
            for id in 0..24 {
                let mut file = original_file.clone();
                file.id = id;
                file.path = std::env::temp_dir()
                    .join(format!("aede-resume-{}-{id}.flac", "a".repeat(800)))
                    .to_string_lossy()
                    .into_owned();
                let mut track = original_track.clone();
                track.id = id;
                track.file_id = id;
                catalog.files.push(file);
                catalog.tracks.push(track);
                catalog.releases[0].track_ids.push(id);
            }
            (
                aede_core::user::EntityRef::of(catalog, aede_core::model::EntityKind::Release, 0)
                    .unwrap()
                    .to_token(),
                catalog
                    .files
                    .iter()
                    .map(|file| file.path.clone())
                    .collect::<Vec<_>>(),
            )
        };
        let body = serde_json::json!({"release":reference,"skip_files":paths[..23]}).to_string();
        assert!(body.len() > MAX_BODY);
        assert!(body.len() < 64 * 1024);
        assert!(
            check_route(
                State(state.clone()),
                request("POST", "/api/admin/v1/check", body)
            )
            .await
            .is_ok()
        );
        let JobRequest::Check(check) = received.recv_timeout(Duration::from_secs(2)).unwrap()
        else {
            panic!("exact remaining file expected")
        };
        assert_eq!(check.files, paths[23..]);
    });
}

#[test]
fn album_decode_resume_refuses_unbounded_completed_file_bodies() {
    runtime().block_on(async {
        let state = state(|_, _| panic!("oversized request must not start a decoder"));
        let body = serde_json::json!({"release":"release:fixture","skip_files":["a".repeat(MAX_CHECK_BODY)]}).to_string();
        let failure = check_route(State(state.clone()), request("POST", "/api/admin/v1/check", body)).await.unwrap_err();
        assert_eq!(failure.code, "invalid_body");
        assert!(state.jobs.data.lock().unwrap().tasks.is_empty());
    });
}

#[test]
fn exact_credit_tasks_retain_scope_and_publish_only_monotone_finished_lookups() {
    runtime().block_on(async {
        let (published, seen) = std::sync::mpsc::channel();
        let state = state(move |request, _| {
            let JobRequest::Fetch(fetch) = request else {
                panic!("expected fetch")
            };
            assert!(fetch.credits && fetch.targets.is_empty());
            assert!(fetch.reference.as_deref().unwrap().starts_with("track:"));
            fetch.credit_progress.report(0, 2, 0);
            fetch.credit_progress.report(1, 2, 0);
            fetch.credit_progress.report(0, 2, 0);
            fetch.credit_progress.report(1, 3, 0);
            fetch.credit_progress.report(2, 2, 1);
            fetch.credit_progress.report(3, 2, 1);
            published.send(()).unwrap();
            Ok(JobOutput::default())
        });
        let reference = {
            let mut guard = state.catalog.write().await;
            let catalogue = guard.as_mut().unwrap();
            catalogue.recordings[0].mbid = Some("11111111-1111-4111-8111-111111111111".into());
            EntityRef::of(catalogue, EntityKind::Track, 0)
                .unwrap()
                .to_token()
        };
        let invalid =
            serde_json::json!({"reference":reference,"credits":true,"targets":["Same Song"]});
        let rejected = fetch_route(
            State(state.clone()),
            request("POST", "/api/admin/v1/fetch", invalid.to_string()),
        )
        .await;
        assert_eq!(rejected.err().unwrap().status, StatusCode::BAD_REQUEST);
        let input = serde_json::json!({"reference":reference,"credits":true,"yes":true});
        let reply = fetch_route(
            State(state.clone()),
            request("POST", "/api/admin/v1/fetch", input.to_string()),
        )
        .await
        .unwrap();
        assert_eq!(reply.status(), StatusCode::ACCEPTED);
        let accepted: serde_json::Value =
            serde_json::from_slice(&to_bytes(reply.into_body(), MAX_BODY).await.unwrap()).unwrap();
        let id = accepted["task_id"].as_u64().unwrap();
        tokio::time::timeout(Duration::from_secs(2), wait_for_jobs(&state))
            .await
            .unwrap();
        seen.try_recv().unwrap();
        let task = state.jobs.get(id).unwrap();
        assert_eq!(task.reference.as_deref(), Some(reference.as_str()));
        assert_eq!(task.status, Status::Completed);
        let progress = task.progress.unwrap();
        assert_eq!(
            (
                progress.phase,
                progress.done,
                progress.total,
                progress.failed
            ),
            ("credits", 2, 2, 1)
        );
    });
}

#[test]
fn artwork_family_retries_accept_the_public_full_flag_and_preserve_scope() {
    runtime().block_on(async {
        for family in ["portrait", "banner", "background"] {
            let selected = family.to_string();
            let state = state(move |job, _| {
                let JobRequest::Fetch(fetch) = job else { panic!("expected artwork fetch") };
                assert_eq!(fetch.targets, ["Example Ensemble"]);
                assert!(fetch.full);
                assert_eq!(fetch.portraits, selected == "portrait");
                assert_eq!(fetch.fanart, selected != "portrait");
                assert_eq!(fetch.banners, selected == "banner");
                Ok(JobOutput::default())
            });
            let payload = if family == "portrait" {
                serde_json::json!({"targets":["Example Ensemble"],"portraits":true,"full":true,"yes":true})
            } else {
                serde_json::json!({"targets":["Example Ensemble"],"fanart":true,"full":true,"banners":family=="banner","no_logo":true,"no_label_logo":true,"no_portrait":true,"no_banner":family!="banner","no_background":family!="background","no_album_cover":true,"no_cdart":true,"yes":true})
            };
            let response = fetch_route(State(state.clone()), request("POST", "/api/admin/v1/fetch", payload.to_string())).await.unwrap_or_else(|failure| panic!("family {family} rejected: {}", failure.code));
            let id = accepted_id(response).await;
            wait_for_jobs(&state).await;
            assert_eq!(state.jobs.get(id).unwrap().status, Status::Completed);
        }
    });
}
