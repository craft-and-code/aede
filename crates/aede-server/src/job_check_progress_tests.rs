use super::*;
use crate::jobs::{JobRegistry, JobRequest};
fn output(files: serde_json::Value, failed: bool) -> JobOutput {
    JobOutput {
        stdout: serde_json::json!({"version":1,"files":files}).to_string(),
        exit_code: i32::from(failed),
        ..Default::default()
    }
}
fn row(path: &str) -> serde_json::Value {
    serde_json::json!({"path":path,"status":"ok","verifier":"Rust"})
}
#[test]
fn snapshots_accept_only_bounded_exact_unique_and_consistent_completed_files() {
    let expected: Vec<String> = vec!["/fixture/first.flac".into(), "/fixture/second.flac".into()];
    let first = output(serde_json::json!([row(&expected[0])]), false);
    assert_eq!(
        snapshot_rows(&first, &expected).unwrap(),
        [row(&expected[0])]
    );
    for invalid in [
        output(serde_json::json!([]), false),
        output(serde_json::json!([row("/foreign.flac")]), false),
        output(serde_json::json!([row(&expected[1])]), false),
        output(
            serde_json::json!([row(&expected[1]), row(&expected[0])]),
            false,
        ),
        output(
            serde_json::json!([row(&expected[0]), row(&expected[0])]),
            false,
        ),
        JobOutput {
            output_truncated: true,
            ..first.clone()
        },
        JobOutput {
            exit_code: 1,
            ..first.clone()
        },
        JobOutput {
            stderr: "unexpected".into(),
            ..first.clone()
        },
        JobOutput {
            stdout: "x".repeat(MAX_OUTPUT + 1),
            ..first.clone()
        },
    ] {
        assert_eq!(snapshot_rows(&invalid, &expected), None);
    }
}
#[test]
fn snapshots_are_live_monotone_and_cannot_change_terminal_or_other_tasks() {
    let mut state = crate::test_support::sample_state();
    state.jobs = Arc::new(JobRegistry::default());
    state.jobs.insert(1, "album_decode_test").unwrap();
    state.jobs.insert(2, "album_decode_test").unwrap();
    state.jobs.running(1).unwrap();
    let check = bind(
        &state,
        1,
        CheckRequest::from(vec![
            "/first.flac".into(),
            "/second.flac".into(),
            "/third.flac".into(),
        ]),
    );
    check.report(output(serde_json::json!([row("/first.flac")]), false));
    let first = state.jobs.get(1).unwrap();
    assert_eq!(first.status, Status::Running);
    assert!(first.result.is_none());
    assert!(first.partial_result.is_some());
    assert!(state.jobs.get(2).unwrap().partial_result.is_none());
    let retained = first.partial_result.unwrap().stdout;
    check.report(output(
        serde_json::json!([row("/second.flac"), row("/third.flac")]),
        false,
    ));
    let mut rewritten = row("/first.flac");
    rewritten["status"] = "ko".into();
    check.report(output(
        serde_json::json!([rewritten, row("/second.flac")]),
        true,
    ));
    assert_eq!(
        state.jobs.get(1).unwrap().partial_result.unwrap().stdout,
        retained
    );
    check.report(output(
        serde_json::json!([row("/first.flac"), row("/second.flac")]),
        false,
    ));
    check.report(output(serde_json::json!([row("/first.flac")]), false));
    assert_eq!(
        snapshot_rows(
            state.jobs.get(1).unwrap().partial_result.as_ref().unwrap(),
            &check.files
        )
        .map(|rows| rows.len()),
        Some(2)
    );
    state
        .jobs
        .finish(1, Ok(JobOutput::default()), false, |_| {})
        .unwrap();
    check.report(output(serde_json::json!([row("/first.flac")]), false));
    let task = state.jobs.get(1).unwrap();
    assert_eq!(task.status, Status::Failed);
    assert_eq!(task.error.unwrap().code, "decode_report_incomplete");
    let _ = JobRequest::Check(check);
}

#[test]
fn incomplete_final_reports_keep_the_last_valid_album_verdicts() {
    let state = crate::test_support::sample_state();
    let paths = vec!["/first.flac".into(), "/second.flac".into()];
    let partial = output(serde_json::json!([row("/first.flac")]), false);
    let complete = output(
        serde_json::json!([row("/first.flac"), row("/second.flac")]),
        false,
    );
    let cases = [
        (
            JobOutput {
                stdout: "x".repeat(MAX_OUTPUT + 1),
                ..Default::default()
            },
            true,
        ),
        (
            JobOutput {
                exit_code: 1,
                stdout: "{".into(),
                ..Default::default()
            },
            true,
        ),
        (
            output(serde_json::json!([row("/second.flac")]), false),
            true,
        ),
        (partial.clone(), true),
        (
            JobOutput {
                exit_code: 1,
                ..complete.clone()
            },
            true,
        ),
        (
            output(
                serde_json::json!([row("/first.flac"), row("/different.flac")]),
                false,
            ),
            true,
        ),
        (
            JobOutput {
                stderr: "decoder warning".into(),
                ..complete
            },
            false,
        ),
    ];
    for (index, (final_report, keep)) in cases.into_iter().enumerate() {
        let id = (index + 1) as u64;
        state.jobs.insert(id, "album_decode_test").unwrap();
        state.jobs.running(id).unwrap();
        bind(&state, id, CheckRequest::from(paths.clone())).report(partial.clone());
        assert!(state.jobs.get(id).unwrap().partial_result.is_some());
        state
            .jobs
            .finish(id, Ok(final_report), false, |_| {})
            .unwrap();
        let finished = state.jobs.get(id).unwrap();
        assert_eq!(
            finished.status,
            if keep {
                Status::Failed
            } else {
                Status::Completed
            }
        );
        assert_eq!(
            finished.partial_result.map(|snapshot| snapshot.stdout),
            keep.then(|| partial.stdout.clone())
        );
        assert_eq!(finished.result.unwrap().output_truncated, index == 0);
    }
}
