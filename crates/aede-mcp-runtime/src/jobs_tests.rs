use super::*;
#[path = "jobs_test_support.rs"]
mod support;
use support::*;

#[test]
fn closed_job_owner_refuses_a_late_queued_start() {
    let folder = Folder::new();
    let mut jobs = runner(&folder);
    jobs.close();
    assert!(
        jobs.start(arguments(), None)
            .unwrap_err()
            .contains("closed")
    );
}

#[test]
fn exact_argument_vectors_and_finite_stdin_reach_only_the_configured_child() {
    let folder = Folder::new();
    let mut jobs = runner(&folder);
    let initial = jobs
        .start(
            arguments(),
            Some(json!({"text":"literal ; $(no-shell) & \"quotes\""}).to_string()),
        )
        .unwrap();
    let status = complete(&mut jobs, initial["job"].as_u64().unwrap());
    assert_eq!(status["success"], true);
    assert_eq!(status["exit_code"], 0);
    assert!(
        status["stdout"]["text"]
            .as_str()
            .unwrap()
            .contains("literal ; $(no-shell) & \"quotes\"")
    );
    assert_eq!(status["input_error"], Value::Null);
    assert_eq!(std::fs::read_dir(&folder.0).unwrap().count(), 0);
}

#[test]
fn large_stdout_and_stderr_drain_without_deadlocking_and_report_truncation() {
    let folder = Folder::new();
    let mut jobs = runner(&folder);
    let initial = jobs
        .start(arguments(), Some(json!({"bytes":400000}).to_string()))
        .unwrap();
    let status = complete(&mut jobs, initial["job"].as_u64().unwrap());
    assert_eq!(status["success"], true);
    for key in ["stdout", "stderr"] {
        assert_eq!(status[key]["truncated"], true);
        assert!(status[key]["bytes"].as_u64().unwrap() >= 400000);
        assert!(status[key]["text"].as_str().unwrap().len() <= 256 * 1024);
    }
}

#[test]
fn a_running_owned_group_can_be_stopped_and_unknown_process_identifiers_are_refused() {
    let folder = Folder::new();
    let mut jobs = runner(&folder);
    assert!(jobs.status(u64::MAX, true).is_err());
    let initial = jobs
        .start(arguments(), Some(json!({"sleep":true}).to_string()))
        .unwrap();
    let id = initial["job"].as_u64().unwrap();
    let stopped = jobs.status(id, true).unwrap();
    assert_eq!(stopped["running"], false);
    assert_eq!(stopped["stopped"], true);
    assert_eq!(stopped["success"], false);
    assert_eq!(complete(&mut jobs, id)["running"], false);
}

#[test]
fn argument_and_concurrency_limits_preserve_the_fixed_catalogue() {
    let folder = Folder::new();
    let mut jobs = runner(&folder);
    for args in [
        vec!["--data=elsewhere".into()],
        vec!["--data".into(), "elsewhere".into()],
        vec!["\0".into()],
        vec!["x".repeat(128 * 1024 + 1)],
    ] {
        assert!(jobs.start(args, None).is_err());
    }
    for _ in 0..4 {
        jobs.start(arguments(), Some(json!({"sleep":true}).to_string()))
            .unwrap();
    }
    assert!(jobs.start(arguments(), None).is_err());
    // Dropping the registry retires every still-running owned group.
}

#[test]
fn an_early_child_exit_reports_complete_but_undelivered_stdin() {
    let folder = Folder::new();
    let mut jobs = runner(&folder);
    let initial = jobs
        .start(vec!["--list".into()], Some("x".repeat(1024 * 1024)))
        .unwrap();
    let status = complete(&mut jobs, initial["job"].as_u64().unwrap());
    assert_eq!(status["success"], true);
    assert_eq!(status["input_complete"], true);
    assert!(status["input_error"].is_string());
}

#[test]
fn stop_retires_descendants_that_retain_pipes_after_the_parent_exits() {
    let folder = Folder::new();
    let mut jobs = runner(&folder);
    let initial = jobs
        .start(arguments(), Some(json!({"descendant":true}).to_string()))
        .unwrap();
    let id = initial["job"].as_u64().unwrap();
    let marker = folder.0.join("descendant-address");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !marker.exists() {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let address = std::fs::read_to_string(marker).unwrap();
    // The parent test harness exits while the descendant keeps both inherited pipes open.
    std::thread::sleep(std::time::Duration::from_millis(100));
    jobs.status(id, false).unwrap();
    let stop = jobs.status(id, true).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
    while std::net::TcpStream::connect(&address).is_ok() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let retained = std::net::TcpStream::connect(&address).is_ok();
    if retained {
        // Retire our own fixture even when testing the broken implementation.
        let job = jobs.jobs.get_mut(&id).unwrap();
        job.group.terminate(&mut job.child).unwrap();
    }
    assert!(
        !retained,
        "An exited job left its owned descendant and output pipes running"
    );
    assert_eq!(complete(&mut jobs, id)["running"], false);
    if stop["stopped"] == true {
        assert_eq!(
            stop["success"], false,
            "Stopping a live group is not successful completion"
        );
    }
}

#[test]
fn jobs_are_private_and_only_finished_records_are_evicted() {
    let folder = Folder::new();
    let mut jobs = runner(&folder);
    let mut other = runner(&folder);
    let active = jobs
        .start(arguments(), Some(json!({"sleep":true}).to_string()))
        .unwrap();
    let id = active["job"].as_u64().unwrap();
    assert!(other.status(id, false).is_err());
    assert!(other.status(id, true).is_err());
    for _ in 0..16 {
        let started = jobs.start(arguments(), Some("{}".into())).unwrap();
        complete(&mut jobs, started["job"].as_u64().unwrap());
    }
    assert_eq!(jobs.jobs.len(), 16);
    assert!(jobs.status(id + 1, false).is_err());
    assert_eq!(jobs.status(id + 2, false).unwrap()["success"], true);
    assert_eq!(jobs.status(id, true).unwrap()["stopped"], true);
}

#[test]
fn invalid_limits_are_refused_before_any_job_is_allocated() {
    let folder = Folder::new();
    let mut jobs = runner(&folder);
    assert!(jobs.start(vec![String::new(); 1025], None).is_err());
    assert!(
        jobs.start(arguments(), Some("x".repeat(1024 * 1024 + 1)))
            .is_err()
    );
    assert!(jobs.jobs.is_empty());
    assert_eq!(jobs.next, 0);
}

#[test]
fn configuration_allows_a_future_directory_but_not_a_regular_file_as_home() {
    let folder = Folder::new();
    let program = std::env::current_exe().unwrap();
    let profile = runner(&folder).profile;
    let missing = folder.0.join("future");
    assert!(Jobs::new(profile, program.clone(), missing.clone()).is_ok());
    assert!(!missing.exists());
    assert!(Jobs::new(profile, program.clone(), program.clone()).is_err());
    assert!(Jobs::new(profile, program.clone(), PathBuf::from("relative")).is_err());
    assert!(Jobs::new(profile, missing, folder.0.clone()).is_err());
}

#[test]
fn a_failed_spawn_preserves_all_retained_results_and_the_next_job_number() {
    let folder = Folder::new();
    let mut jobs = runner(&folder);
    for id in 1..=16 {
        jobs.start(arguments(), Some("{}".into())).unwrap();
        complete(&mut jobs, id);
    }
    let first = jobs.status(1, false).unwrap();
    let executable = std::mem::replace(&mut jobs.executable, folder.0.join("missing"));
    assert!(jobs.start(arguments(), None).is_err());
    assert_eq!(jobs.status(1, false).unwrap(), first);
    jobs.executable = executable;
    let next = jobs.start(arguments(), Some("{}".into())).unwrap();
    assert_eq!(next["job"], 17);
    assert!(jobs.status(1, false).is_err());
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
#[test]
fn finished_jobs_do_not_leave_silent_descendants_on_disconnect() {
    let folder = Folder::new();
    let mut jobs = runner(&folder);
    let initial = jobs
        .start(
            arguments(),
            Some(json!({"descendant":true,"silent":true}).to_string()),
        )
        .unwrap();
    let status = complete(&mut jobs, initial["job"].as_u64().unwrap());
    assert_eq!(status["success"], true);
    let address = std::fs::read_to_string(folder.0.join("descendant-address")).unwrap();
    jobs.close();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
    while std::net::TcpStream::connect(&address).is_ok() {
        assert!(
            std::time::Instant::now() < deadline,
            "A child without shared pipes survived disconnection"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}
