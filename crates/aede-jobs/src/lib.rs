//! In-process job lifecycle shared by the two HTTP hosts.
#![forbid(unsafe_code)]
use serde::Serialize;
use std::collections::BTreeMap;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

pub const MAX_ACTIVE: usize = 4;
pub const MAX_RETAINED: usize = 64;
pub const MAX_OUTPUT: usize = 64 * 1024;

/// Bounded captured output of the existing command implementation.
#[derive(Clone, Debug, Default, Serialize)]
pub struct JobOutput {
    /// CLI exit code: zero succeeds; a cancelled callback normally returns 130.
    pub exit_code: i32,
    /// Standard output, retained at most 64 KiB on a UTF-8 boundary.
    pub stdout: String,
    /// Standard error, retained at most 64 KiB on a UTF-8 boundary.
    pub stderr: String,
    /// Either captured stream was shortened; retained output is incomplete.
    pub output_truncated: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Queued,
    Running,
    Completed,
    Failed,
    Cancelled,
}

impl Status {
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }
}

#[derive(Clone, Serialize)]
pub struct Failure {
    pub code: &'static str,
    pub message: String,
}

/// Real per-file progress of native background work, without private rule labels.
#[derive(Clone, Default, Serialize)]
pub struct NativeProgress {
    pub phase: &'static str,
    pub done: usize,
    pub total: usize,
    pub analyzed: usize,
    pub reused: usize,
    pub failed: usize,
}
#[derive(Clone, Serialize)]
#[serde(bound(serialize = ""))]
pub struct Task<C> {
    pub task_id: u64,
    pub task_kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    pub status: Status,
    pub cancel_requested: bool,
    #[serde(skip)]
    pub publishing: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress: Option<NativeProgress>,
    pub result: Option<JobOutput>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub partial_result: Option<JobOutput>,
    #[serde(skip)]
    pub context: C,
    pub error: Option<Failure>,
    #[serde(skip)]
    cancellation: Arc<AtomicBool>,
}

impl JobOutput {
    pub fn bound(&mut self) {
        for text in [&mut self.stdout, &mut self.stderr] {
            if text.len() > MAX_OUTPUT {
                let mut at = MAX_OUTPUT;
                while !text.is_char_boundary(at) {
                    at -= 1;
                }
                text.truncate(at);
                self.output_truncated = true;
            }
            // Truncating a String keeps the whole capture allocation alive.
            if text.capacity() > MAX_OUTPUT {
                text.shrink_to_fit();
            }
        }
    }
}

impl<C> Task<C> {
    pub fn queued(task_id: u64, task_kind: &'static str, context: C) -> Self {
        Self {
            task_id,
            task_kind,
            context,
            status: Status::Queued,
            reference: None,
            cancel_requested: false,
            publishing: false,
            progress: None,
            result: None,
            partial_result: None,
            error: None,
            cancellation: Arc::new(AtomicBool::new(false)),
        }
    }
    pub fn cancellation(&self) -> Arc<AtomicBool> {
        self.cancellation.clone()
    }

    /// None means an invalid transition. A previously cancelled queue entry
    /// stays queued until the worker acknowledges it without starting work.
    pub fn start(&mut self) -> Option<bool> {
        if self.status != Status::Queued {
            return None;
        }
        if self.cancel_requested {
            return Some(false);
        }
        self.status = Status::Running;
        Some(true)
    }
    pub fn request_cancel(&mut self) -> bool {
        if self.status.is_terminal() || self.publishing {
            return false;
        }
        self.cancel_requested = true;
        self.cancellation.store(true, Ordering::Release);
        true
    }
    pub fn outcome(&self, exit_code: i32, publication_failed: bool) -> Status {
        if exit_code == 130 && self.cancel_requested {
            Status::Cancelled
        } else if exit_code == 0 && !publication_failed {
            Status::Completed
        } else {
            Status::Failed
        }
    }
}

/// Call after capacity admission and before insertion. Active work is never evicted.
pub fn make_room<C>(tasks: &mut BTreeMap<u64, Task<C>>) {
    if tasks.len() >= MAX_RETAINED
        && let Some(oldest) = tasks
            .iter()
            .find(|(_, task)| task.status.is_terminal())
            .map(|(&id, _)| id)
    {
        tasks.remove(&oldest);
    }
}

pub fn parse_id(raw: &str) -> Option<u64> {
    if raw.is_empty() || !raw.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    raw.parse().ok().filter(|n| *n > 0)
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
