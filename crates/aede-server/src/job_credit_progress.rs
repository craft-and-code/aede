//! Publish numeric credit lookup progress from an admitted worker.
use super::*;

/// Reserved numeric worker record; never contains a title, path or credential.
pub const CREDIT_PROGRESS_PREFIX: &str = "\x1eAEDE_CREDITS ";
/// Reserved numeric contributor-portrait progress record.
pub const PORTRAIT_PROGRESS_PREFIX: &str = "\x1eAEDE_PORTRAITS ";
/// Reserved numeric local fingerprint progress record.
pub const FINGERPRINT_PROGRESS_PREFIX: &str = "\x1eAEDE_FINGERPRINT ";

type Publish = dyn Fn(bool, usize, usize, usize) + Send + Sync;

/// Optional process-local progress observer for an enrichment job.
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
            publish(false, done, total, failed);
        }
    }

    /// Report finished contributor portrait checks within the current stage.
    pub fn report_portraits(&self, done: usize, total: usize, failed: usize) {
        if let Some(publish) = &self.0 {
            publish(true, done, total, failed);
        }
    }
}

pub(super) fn bind(
    state: &ApiState,
    id: u64,
    default_phase: &'static str,
    reference: Option<String>,
) -> CreditProgressSink {
    let registry = Arc::downgrade(&state.jobs);
    let events = state.events.clone();
    CreditProgressSink(Some(Arc::new(move |portraits, done, total, failed| {
        if failed > done
            || done > total
            || (!portraits && default_phase != "fingerprint" && total > 16_384)
            || (portraits && default_phase != "enrichment")
        {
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
        let phase = if portraits {
            "portraits"
        } else {
            default_phase
        };
        if task.status != Status::Running
            || task.publishing
            || task.reference != reference
            || task.progress.as_ref().is_some_and(|old| {
                // Keep the actionable item counts when the outer worker reports
                // completion of the enrichment stage that contained them.
                (old.phase == "portraits" && phase == "enrichment")
                    || (old.phase == phase
                        && (old.total != total
                            || old.done > done
                            || old.failed > failed
                            || old.analyzed > done - failed))
            })
        {
            return;
        }
        task.progress = Some(NativeProgress {
            phase,
            done,
            total,
            analyzed: done - failed,
            reused: 0,
            failed,
        });
        let task_kind = task.task_kind;
        let _ = events.send(CatalogEvent::TaskProgress {
            task_id: id,
            task_kind,
            phase,
            done,
            total,
        });
    })))
}
