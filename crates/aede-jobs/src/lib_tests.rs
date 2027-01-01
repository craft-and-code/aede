use super::*;

#[test]
fn positive_decimal_ids_and_bounded_utf8_output() {
    for s in ["", "+1", "-1", "0", " 1", "18446744073709551616", "1.5"] {
        assert_eq!(parse_id(s), None);
    }
    assert_eq!(parse_id("0012"), Some(12));
    let full = "a".repeat(MAX_OUTPUT - 1);
    let mut result = JobOutput {
        stdout: format!("{full}é"),
        stderr: "b".repeat(MAX_OUTPUT + 1),
        ..Default::default()
    };
    result.bound();
    assert_eq!(result.stdout, full);
    assert_eq!(result.stderr.len(), MAX_OUTPUT);
    assert!(result.output_truncated);
}

#[test]
fn cancellation_is_cooperative_and_private_state_stays_private() {
    let mut task = Task::queued(7, "check", "owner-only");
    let stop = task.cancellation();
    assert_eq!(task.outcome(130, false), Status::Failed);
    assert!(task.request_cancel());
    assert!(stop.load(Ordering::Acquire));
    assert_eq!(task.start(), Some(false));
    assert_eq!(task.outcome(130, false), Status::Cancelled);
    assert_eq!(task.outcome(0, false), Status::Completed);
    assert_eq!(task.outcome(0, true), Status::Failed);
    assert_eq!(
        serde_json::to_value(task).unwrap(),
        serde_json::json!({"task_id":7,"task_kind":"check","status":"queued","cancel_requested":true,"result":null,"error":null})
    );
}

#[test]
fn retention_preserves_live_work_and_publication_refuses_late_cancellation() {
    let mut tasks = BTreeMap::new();
    for id in 1..=MAX_RETAINED as u64 {
        let mut task = Task::queued(id, "scan", ());
        if id != 1 {
            task.status = Status::Completed;
        }
        tasks.insert(id, task);
    }
    make_room(&mut tasks);
    assert!(!tasks.contains_key(&2));
    let task = tasks.get_mut(&1).unwrap();
    assert_eq!(task.start(), Some(true));
    assert_eq!(task.start(), None);
    task.publishing = true;
    assert!(!task.request_cancel());
    assert!(!task.cancellation().load(Ordering::Acquire));
}

#[test]
fn cancellation_does_not_make_an_already_started_worker_startable_again() {
    let mut task = Task::queued(7, "scan", ());
    assert_eq!(task.start(), Some(true));
    assert!(task.request_cancel());
    assert_eq!(task.start(), None);
    task.status = task.outcome(130, false);
    assert_eq!(task.start(), None);
    assert!(!task.request_cancel());
}

#[test]
fn retained_streams_release_oversized_capture_buffers() {
    let mut output = JobOutput {
        stdout: "a".repeat(MAX_OUTPUT * 8),
        stderr: String::with_capacity(MAX_OUTPUT * 3),
        ..Default::default()
    };
    output.stderr.push_str("detail");
    output.bound();
    assert_eq!(output.stdout.len(), MAX_OUTPUT);
    assert_eq!(output.stderr, "detail");
    assert!(output.stdout.capacity() <= MAX_OUTPUT);
    assert!(output.stderr.capacity() <= MAX_OUTPUT);
}
