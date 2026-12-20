//! Private, bounded per-file snapshots for one admitted album check.
use super::{ApiState, JobOutput, MAX_OUTPUT, Status};
use std::sync::Arc;

/// Exact admitted files with an optional process-local progress sink; never supplied over HTTP.
#[derive(Clone)]
pub struct CheckRequest {
    /// Current edition file paths, bounded and validated by the task admission policy.
    pub files: Vec<String>,
    publish: Option<Arc<dyn Fn(JobOutput) + Send + Sync>>,
}
impl std::fmt::Debug for CheckRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CheckRequest")
            .field("files", &self.files)
            .finish_non_exhaustive()
    }
}
impl From<Vec<String>> for CheckRequest {
    fn from(files: Vec<String>) -> Self {
        Self {
            files,
            publish: None,
        }
    }
}
impl CheckRequest {
    /// Publish only fully decoded file verdicts; no raw bytes enter public activity events.
    pub fn report(&self, result: JobOutput) {
        if let Some(publish) = &self.publish {
            publish(result);
        }
    }
}
pub(super) fn bind(state: &ApiState, id: u64, mut check: CheckRequest) -> CheckRequest {
    let expected: Arc<[String]> = check.files.clone().into();
    if let Ok(mut data) = state.jobs.data.lock()
        && let Some(task) = data.tasks.get_mut(&id)
        && task.task_kind == "album_decode_test"
        && !task.status.is_terminal()
    {
        task.check_paths = Some(expected.clone());
    }
    let jobs = Arc::downgrade(&state.jobs);
    check.publish = Some(Arc::new(move |output| {
        let Some(files) = snapshot_rows(&output, &expected) else {
            return;
        };
        let Some(jobs) = jobs.upgrade() else {
            return;
        };
        let Ok(mut data) = jobs.data.lock() else {
            return;
        };
        let Some(task) = data.tasks.get_mut(&id) else {
            return;
        };
        if task.status != Status::Running
            || task.publishing
            || task.task_kind != "album_decode_test"
        {
            return;
        }
        if let Some(previous) = task
            .partial_result
            .as_ref()
            .and_then(|held| snapshot_rows(held, &expected))
            && (files.len() <= previous.len() || !files.starts_with(&previous))
        {
            return;
        }
        task.partial_result = Some(output);
    }));
    check
}
fn snapshot_rows(output: &JobOutput, expected: &[String]) -> Option<Vec<serde_json::Value>> {
    if !output.stderr.is_empty() {
        return None;
    }
    validated_rows(output, expected)
}

fn validated_rows(output: &JobOutput, expected: &[String]) -> Option<Vec<serde_json::Value>> {
    if output.output_truncated
        || output.stdout.len() > MAX_OUTPUT
        || !matches!(output.exit_code, 0 | 1)
    {
        return None;
    }
    let files = report_rows(output)?;
    if files.is_empty() || files.len() > expected.len() {
        return None;
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut failed = false;
    for (file, expected_path) in files.iter().zip(expected) {
        let path = file.get("path")?.as_str()?;
        if path != expected_path.as_str() || !seen.insert(path) {
            return None;
        }
        match file.get("status")?.as_str()? {
            "ko" => failed = true,
            "ok" | "no_hash" => {}
            _ => return None,
        }
        let verifier = file.get("verifier")?.as_str()?;
        if verifier.trim().is_empty() || verifier.len() > 256 {
            return None;
        }
        if let Some(message) = file.get("message")
            && message.as_str()?.len() > 4096
        {
            return None;
        }
    }
    (failed == (output.exit_code == 1)).then_some(files)
}

pub(super) fn complete_report(
    output: &JobOutput,
    expected: &[String],
    partial: Option<&JobOutput>,
) -> bool {
    validated_rows(output, expected).is_some_and(|rows| {
        rows.len() == expected.len()
            && partial.is_none_or(|held| {
                report_rows(held).is_some_and(|previous| rows.starts_with(&previous))
            })
    })
}

fn report_rows(output: &JobOutput) -> Option<Vec<serde_json::Value>> {
    let mut value: serde_json::Value = serde_json::from_str(&output.stdout).ok()?;
    if value.get("version")?.as_u64()? != 1 {
        return None;
    }
    match value.as_object_mut()?.remove("files")? {
        serde_json::Value::Array(files) => Some(files),
        _ => None,
    }
}
#[cfg(test)]
#[path = "job_check_progress_tests.rs"]
mod tests;
