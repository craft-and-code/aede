//! Publish numeric credit lookup progress from an admitted worker.
use super::*;

/// Reserved numeric worker record; never contains a title, path or credential.
pub const CREDIT_PROGRESS_PREFIX: &str = "\x1eAEDE_CREDITS ";

type Publish = dyn Fn(usize, usize, usize) + Send + Sync;

/// Optional process-local progress observer for an exact credit job.
#[derive(Clone, Default)]
pub struct CreditProgressSink(Option<Arc<Publish>>);

impl std::fmt::Debug for CreditProgressSink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CreditProgressSink").finish_non_exhaustive()
    }
}

impl CreditProgressSink {
    /// Report finished lookups, total planned lookups and unsuccessful answers.
    pub fn report(&self, done: usize, total: usize, failed: usize) {
        if let Some(publish) = &self.0 {
            publish(done, total, failed);
        }
    }
}

pub(super) fn bind(state: &ApiState, id: u64) -> CreditProgressSink {
    let registry = Arc::downgrade(&state.jobs);
    let events = state.events.clone();
    CreditProgressSink(Some(Arc::new(move |done, total, failed| {
        if failed > done || done > total || total > 16384 {
            return;
        }
        let Some(registry) = registry.upgrade() else {
            return;
        };
        let Ok(mut data) = registry.data.lock() else {
            return;
        };
        let Some(task) = data.tasks.get_mut(&id) else {
            return;
        };
        if task.status != Status::Running
            || task.reference.is_none()
            || task.progress.as_ref().is_some_and(|old| {
                old.total != total
                    || old.done > done
                    || old.failed > failed
                    || old.analyzed > done - failed
            })
        {
            return;
        }
        task.progress = Some(NativeProgress {
            phase: "credits",
            done,
            total,
            analyzed: done - failed,
            reused: 0,
            failed,
        });
        let task_kind = task.task_kind;
        drop(data);
        let _ = events.send(CatalogEvent::TaskProgress {
            task_id: id,
            task_kind,
            phase: "credits",
            done,
            total,
        });
    })))
}
