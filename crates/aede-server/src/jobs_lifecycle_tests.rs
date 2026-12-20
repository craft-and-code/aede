use super::tests::{accepted_id, runtime, state};
use super::*;

#[test]
fn cancelled_http_job_never_announces_work_when_still_waiting_for_a_worker() {
    tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let state = state(|_, _| unreachable!());
            let (release, blocker) = crate::test_support::hold_blocking_worker().await;
            let mut events = state.events.subscribe();
            let id = accepted_id(enqueue(state.clone(), JobRequest::Scan(ScanRequest::default())).unwrap()).await;
            tokio::task::yield_now().await;
            assert_eq!(state.jobs.get(id).unwrap().status, Status::Queued);
            state.jobs.cancel(id).unwrap();
            drop(release);
            blocker.await.unwrap();
            tokio::time::timeout(Duration::from_secs(3), wait_for_jobs(&state)).await.unwrap();
            assert_eq!(state.jobs.get(id).unwrap().status, Status::Cancelled);
            assert!(matches!(events.try_recv().unwrap(), CatalogEvent::TaskFailed { task_id, code: "task_cancelled", .. } if task_id == id));
            assert!(events.try_recv().is_err());
        });
}

#[test]
fn successful_worker_keeps_its_output_when_catalogue_publication_fails() {
    runtime().block_on(async {
        let fixture = crate::accounts_test_support::Fixture::new();
        let dir = fixture.0.data_dir.clone();
        let path = store::catalog_path(&dir);
        let mut state = state(move |_, _| {
            std::fs::write(&path, "{").unwrap();
            Ok(JobOutput { stdout: "worker result".into(), ..Default::default() })
        });
        state.admin.as_mut().unwrap().data_dir = dir;
        let mut events = state.events.subscribe();
        let id = accepted_id(enqueue(state.clone(), JobRequest::Fetch(FetchRequest::default())).unwrap()).await;
        tokio::time::timeout(Duration::from_secs(3), wait_for_jobs(&state)).await.unwrap();
        let task = state.jobs.get(id).unwrap();
        assert_eq!(task.status, Status::Failed);
        assert_eq!(task.error.unwrap().code, "catalog_reload_failed");
        let result = task.result.unwrap();
        assert_eq!(result.exit_code, 0);
        assert_eq!(result.stdout, "worker result");
        let terminal = std::iter::from_fn(|| events.try_recv().ok()).last().unwrap();
        assert!(matches!(terminal, CatalogEvent::TaskFailed { task_id, code: "catalog_reload_failed", .. } if task_id == id));
    });
}

#[test]
fn catalogue_publication_retries_after_another_writer_releases_the_store() {
    runtime().block_on(async {
        let fixture = crate::accounts_test_support::Fixture::new();
        let dir = fixture.0.data_dir.clone();
        let mut state = state(|_, _| Ok(JobOutput::default()));
        state.admin.as_mut().unwrap().data_dir = dir.clone();
        let mut update = state.catalog.read().await.as_ref().unwrap().clone();
        update.scanned_at += 1;
        store::save_catalog_only(&update, &store::catalog_path(&dir)).unwrap();
        let writer = aede_core::store_lock::StoreLock::acquire(&dir).unwrap();
        let mut events = state.events.subscribe();
        let id = accepted_id(enqueue(state.clone(), JobRequest::Fetch(FetchRequest::default())).unwrap()).await;
        let publishing = async {
            loop {
                if matches!(events.recv().await.unwrap(), CatalogEvent::TaskProgress { task_id, phase: "refreshing", .. } if task_id == id) {
                    break;
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(3), publishing).await.unwrap();
        assert!(tokio::time::timeout(Duration::from_millis(100), wait_for_jobs(&state)).await.is_err());
        assert_eq!(state.jobs.get(id).unwrap().status, Status::Running);
        drop(writer);
        tokio::time::timeout(Duration::from_secs(3), wait_for_jobs(&state)).await.unwrap();
        assert_eq!(state.jobs.get(id).unwrap().status, Status::Completed);
        assert_eq!(crate::runtime::catalog_scanned_at(&state).await, Some(update.scanned_at));
    });
}

#[test]
fn cancelled_native_job_does_not_run_its_queued_callback() {
    tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let state = state(|_, _| unreachable!());
            let mut events = state.events.subscribe();
            let (release, blocker) = crate::test_support::hold_blocking_worker().await;
            let ran = Arc::new(AtomicBool::new(false));
            let called = ran.clone();
            let id = accepted_id(
                enqueue_named_background(state.clone(), "integrity_check", None, move |_, _, _| {
                    called.store(true, Ordering::Release);
                    Ok(JobOutput::default())
                })
                .unwrap(),
            )
            .await;
            state.jobs.cancel(id).unwrap();
            drop(release);
            blocker.await.unwrap();
            tokio::time::timeout(Duration::from_secs(3), wait_for_jobs(&state))
                .await
                .unwrap();

            assert!(!ran.load(Ordering::Acquire));
            let task = state.jobs.get(id).unwrap();
            assert_eq!(task.status, Status::Cancelled);
            assert_eq!(task.result.unwrap().exit_code, 130);
            assert!(matches!(events.try_recv().unwrap(), CatalogEvent::TaskFailed { task_id, code: "task_cancelled", .. } if task_id == id));
            assert!(events.try_recv().is_err());
        });
}

#[test]
fn native_progress_only_changes_the_snapshot_during_work() {
    let state = state(|_, _| unreachable!());
    let mut events = state.events.subscribe();
    let value = |done| NativeProgress {
        phase: "checking",
        done,
        total: 3,
        ..Default::default()
    };
    state.jobs.insert(1, "integrity_check").unwrap();
    progress(&state, 1, value(0)).unwrap();
    assert!(events.try_recv().is_err());
    state.jobs.running(1).unwrap();
    progress(&state, 1, value(1)).unwrap();
    assert!(matches!(
        events.try_recv().unwrap(),
        CatalogEvent::TaskProgress {
            task_id: 1,
            done: 1,
            ..
        }
    ));

    state.jobs.begin_publication(1).unwrap();
    progress(&state, 1, value(2)).unwrap();
    assert!(events.try_recv().is_err());
    finish_job(&state, 1, Ok(JobOutput::default()), None, false, "failed");
    assert!(matches!(
        events.try_recv().unwrap(),
        CatalogEvent::TaskCompleted { task_id: 1, .. }
    ));
    progress(&state, 1, value(3)).unwrap();
    assert!(events.try_recv().is_err());
    assert_eq!(state.jobs.get(1).unwrap().progress.unwrap().done, 1);
}

#[test]
fn shutdown_drain_waits_for_the_completion_event_with_its_catalogue_date() {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let state = state(|_, _| Ok(JobOutput::default()));
            let path = store::catalog_path(&state.admin.as_ref().unwrap().data_dir);
            *state.loaded_stamp.write().await = crate::runtime::storage_stamp(&path);
            let catalog = state.catalog.write().await;
            let date = catalog.as_ref().unwrap().scanned_at;
            let mut events = state.events.subscribe();
            let id = accepted_id(
                enqueue(state.clone(), JobRequest::Fetch(FetchRequest::default())).unwrap(),
            )
            .await;
            tokio::time::timeout(Duration::from_secs(3), async {
                loop {
                    if matches!(events.recv().await.unwrap(), CatalogEvent::TaskProgress {
                        task_id, phase: "refreshing", ..
                    } if task_id == id)
                    {
                        break;
                    }
                }
            })
            .await
            .unwrap();
            assert_eq!(state.jobs.get(id).unwrap().status, Status::Running);
            assert_eq!(
                state.jobs.cancel(id).err().unwrap().code,
                "task_not_cancellable"
            );
            drop(catalog);
            tokio::time::timeout(Duration::from_secs(3), wait_for_jobs(&state))
                .await
                .unwrap();
            assert!(matches!(
                events.try_recv().unwrap(),
                CatalogEvent::TaskCompleted { task_id, scanned_at: Some(scanned_at), .. }
                    if task_id == id && scanned_at == date
            ));
        });
}
