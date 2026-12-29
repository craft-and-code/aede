//! Bounded FIFO admission for short bursts, following @Szpieg0's Aède PR #4.
use super::*;

pub(super) struct Capacity {
    pub requests: usize,
    pub inspections: usize,
}

impl Capacity {
    pub fn for_cpus(cpus: usize) -> Self {
        // Leave CPU and memory headroom for audio and scans, even on large hosts.
        Self {
            requests: cpus.clamp(2, 6),
            inspections: (cpus / 2).clamp(2, 4),
        }
    }
    pub fn host() -> Self {
        Self::for_cpus(std::thread::available_parallelism().map_or(2, usize::from))
    }
}

/// Separate both levels of admission. A second visual request waiting on the
/// decoder must not hold an ordinary HTTP worker while it waits.
#[derive(Clone)]
pub(super) struct Reserved {
    pub access: Arc<Semaphore>,
    pub visual: Arc<Semaphore>,
    pub decode: Arc<Semaphore>,
    pub reports: Arc<Semaphore>,
    pub analysis: Arc<Semaphore>,
}

impl Default for Reserved {
    fn default() -> Self {
        Self {
            access: Arc::new(Semaphore::new(2)),
            visual: Arc::new(Semaphore::new(2)),
            decode: Arc::new(Semaphore::new(1)),
            reports: Arc::new(Semaphore::new(2)),
            analysis: Arc::new(Semaphore::new(1)),
        }
    }
}

impl Reserved {
    pub fn http_slots(&self, request: &Request) -> Option<&Arc<Semaphore>> {
        use axum::http::Method;
        let path = request.uri().path();
        if request.method() == Method::GET
            && matches!(path, "/api/auth/v1/session" | "/api/me/v1/parental")
        {
            return Some(&self.access);
        }
        let read = matches!(*request.method(), Method::GET | Method::HEAD);
        if (read && path == "/api/v1/analysis/report")
            || ((read || request.method() == Method::POST)
                && path == "/api/admin/v1/analysis/import")
        {
            return Some(&self.reports);
        }
        if read
            && (path == "/api/v1/waveform"
                || (path == "/api/v1/artwork" && artwork::is_spectrum_preview(request.uri())))
        {
            return Some(&self.visual);
        }
        None
    }
}

tokio::task_local! {
    // HTTPS runs the handler on a blocking worker, which can outlive the
    // response future. Only waits for admission should stop on disconnect.
    pub(super) static RESPONSE: tokio::sync::watch::Sender<()>;
}

pub(super) async fn queued(slots: &Arc<Semaphore>) -> Option<tokio::sync::OwnedSemaphorePermit> {
    let wait = if cfg!(test) {
        Duration::from_millis(400)
    } else {
        Duration::from_secs(5)
    };
    let permit = tokio::time::timeout(wait, slots.clone().acquire_owned());
    if let Ok(response) = RESPONSE.try_with(Clone::clone) {
        tokio::select! {
            biased;
            _ = response.closed() => None,
            result = permit => result.ok()?.ok(),
        }
    } else {
        permit.await.ok()?.ok()
    }
}

#[cfg(test)]
#[path = "admission_tests.rs"]
mod tests;
