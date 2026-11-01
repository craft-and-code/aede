//! Request-scoped cancellation survives IPC reordering without touching a successor job.
use std::{
    collections::VecDeque,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
const PENDING_LIMIT: usize = 256;
const RECENT_LIMIT: usize = 64;
struct Active {
    id: Option<String>,
    cancel: Arc<AtomicBool>,
}
#[derive(Default)]
pub(super) struct Ownership {
    active: Option<Active>,
    pending: VecDeque<String>,
    recent: VecDeque<String>,
}
impl Ownership {
    pub fn is_active(&self) -> bool {
        self.active.is_some()
    }
    pub fn claim(&mut self, id: Option<String>) -> Result<Arc<AtomicBool>, String> {
        if let Some(id) = &id {
            if let Some(index) = self.pending.iter().position(|v| v == id) {
                self.pending.remove(index);
                self.remember(id.clone());
                return Err("Room measurement cancelled.".into());
            }
            if self.recent.contains(id) {
                return Err("Room measurement request already finished.".into());
            }
        }
        if self.active.is_some() {
            return Err("A room measurement is already running.".into());
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.active = Some(Active {
            id,
            cancel: cancel.clone(),
        });
        Ok(cancel)
    }
    pub fn cancel(&mut self, id: Option<&str>) -> Result<bool, String> {
        if let Some(active) = self.active.as_ref().filter(|a| a.id.as_deref() == id) {
            active.cancel.store(true, Ordering::Release);
            return Ok(true);
        }
        if let Some(id) = id {
            if self.recent.iter().any(|v| v == id) {
                return Ok(false);
            }
            if !self.pending.iter().any(|v| v == id) {
                if self.pending.len() == PENDING_LIMIT {
                    return Err("Too many pending measurement cancellations.".into());
                }
                self.pending.push_back(id.into());
            }
            return Ok(true);
        }
        Ok(false)
    }
    pub fn finish(&mut self) {
        if let Some(id) = self.active.take().and_then(|a| a.id) {
            self.remember(id);
        }
    }
    fn remember(&mut self, id: String) {
        if self.recent.len() == RECENT_LIMIT {
            self.recent.pop_front();
        }
        self.recent.push_back(id);
    }
}
#[cfg(test)]
#[path = "ownership_tests.rs"]
mod tests;
