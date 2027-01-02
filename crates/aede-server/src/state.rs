//! Shared server state and command callbacks.

use super::*;
use std::sync::atomic::AtomicUsize;

/// Process-local activity of accepted scan workers, including publication.
#[derive(Clone, Default)]
pub(super) struct ScanActivity(Arc<AtomicUsize>);

impl ScanActivity {
    pub(super) fn is_running(&self) -> bool {
        self.0.load(Ordering::Acquire) != 0
    }

    pub(super) fn start(&self) -> ScanGuard {
        self.0.fetch_add(1, Ordering::AcqRel);
        ScanGuard(self.0.clone())
    }
}

/// Lives with the actual worker if an HTTP waiter is cancelled or disconnected.
pub(super) struct ScanGuard(Arc<AtomicUsize>);

impl Drop for ScanGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

#[derive(Clone)]
pub(super) struct ApiState {
    #[cfg(all(test, unix))]
    pub(super) source_read_pause: Arc<crate::source_read_test_support::Pause>,
    #[cfg(feature = "fetch")]
    pub(super) physical_providers: Arc<std::sync::Mutex<crate::personal::physical::Providers>>,
    pub(super) artwork_candidates: Arc<std::sync::Mutex<crate::label_logos::review::Candidates>>,
    pub(super) data_dir: PathBuf,
    pub(super) catalog: Arc<RwLock<Option<Catalog>>>,
    pub(super) artwork_revision: Arc<AtomicU64>,
    pub(super) sqlite_scan: Arc<RwLock<Option<u64>>>,
    pub(super) parental: Arc<crate::parental::ViewState>,
    pub(super) statistics: Arc<crate::inspection::StatisticsCache>,
    pub(super) lyrics_timing: Arc<aede_core::lyrics::TimingCache>,
    pub(super) parental_scope: Option<crate::parental::Scope>,
    pub(super) parental_pcm: Option<Arc<crate::parental::pcm::Session>>,
    pub(super) loaded_stamp: Arc<RwLock<Option<runtime::StoreStamp>>>,
    pub(super) reload_gate: Arc<Mutex<()>>,
    pub(super) events: broadcast::Sender<CatalogEvent>,
    pub(super) shutdown: crate::shutdown::Sender,
    pub(super) admin: Option<Admin>,
    pub(super) auth: Arc<auth::AuthState>,
    pub(super) subsonic: Arc<subsonic::authentication::Authentication>,
    pub(super) next_task_id: Arc<AtomicU64>,
    pub(super) scan_activity: ScanActivity,
    pub(super) connection_slots: Arc<Semaphore>,
    pub(super) reserved: admission::Reserved,
    pub(super) remote_request_slots: Arc<Semaphore>,
    pub(super) websocket_slots: Arc<Semaphore>,
    pub(super) playback_slots: Arc<Semaphore>,
    pub(super) artwork_slots: Arc<Semaphore>,
    pub(super) player_profiles: Arc<std::sync::Mutex<std::collections::BTreeSet<(String, String)>>>,
    pub(super) audio_features: Arc<crate::audio_features::FeatureState>,
    pub(super) waveform_retry_delays: Arc<crate::waveform::RetryDelays>,
    pub(super) missing_covers: Arc<crate::missing_cover_cache::CoverService>,
    pub(super) inspection_slots: Arc<Semaphore>,
    #[cfg(feature = "fetch")]
    pub(super) tag_musicbrainz: Arc<crate::file_tags::musicbrainz::Provider>,
    pub(super) playback_preparation_slots: Arc<Semaphore>,
    pub(super) jobs: Arc<jobs::JobRegistry>,
    pub(super) network_audio: Arc<crate::network_audio::NetworkAudio>,
    #[cfg(unix)]
    pub(super) tasks: Arc<delegation::TaskRegistry>,
}

pub(super) type ScanCallback =
    dyn Fn(&mut (dyn FnMut(Progress) + Send)) -> Result<(), String> + Send + Sync;
#[cfg(unix)]
pub(super) type CommandValidator = dyn Fn(&[String], &str) -> bool + Send + Sync;

#[derive(Clone)]
pub(super) struct Admin {
    pub(super) token: String,
    pub(super) data_dir: PathBuf,
    pub(super) scan: Arc<ScanCallback>,
    pub(super) job: Arc<jobs::JobCallback>,
}
