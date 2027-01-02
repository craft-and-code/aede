//! Explicit native preparation; the subsequent PCM producer only applies a frozen gain.
use super::*;
use aede_core::playback::gain_plan::GainPlan;
use std::cell::{Cell, RefCell};

pub(super) const MAX_PREPARATION: Duration = Duration::from_secs(300);
const FAILED: StreamFailure = StreamFailure {
    code: "album_normalization_failed",
    message: "the complete album loudness could not be prepared with the selected decoder policy",
};
const BUSY: StreamFailure = StreamFailure {
    code: "album_normalization_busy",
    message: "album loudness preparation is busy; retry shortly",
};

async fn cancellation(cancelled: &AtomicBool) {
    while !cancelled.load(AtomicOrdering::Acquire) {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

pub(super) struct Prepared {
    sources: Vec<TrackSource>,
    files: Vec<aede_core::playback::loudness::ProgrammeFile>,
    gain: Option<GainPlan>,
    peak_scope: &'static str,
}
impl Prepared {
    pub(super) fn evidence(&self, applied_gain_db: f64) -> serde_json::Value {
        serde_json::json!({"reference":"listening_stereo", "peak_scope":self.peak_scope,
            "peak_measured":self.gain.is_some_and(|gain| gain.source_peak.is_some()),
            "applied_gain_db":applied_gain_db, "source":self.gain.map(|gain| gain.label)})
    }
    pub(super) fn gain(&self) -> Result<Option<GainPlan>, StreamFailure> {
        if self.sources.len() != self.files.len() {
            return Err(StreamFailure::SOURCE_CHANGED);
        }
        for (source, file) in self.sources.iter().zip(&self.files) {
            validate_playback_source(source)?;
            let current = aede_core::playback::loudness::identity_with_rate(
                &source.path,
                file.selection,
                aede_audio::decode::DecodeOptions {
                    assume_alac_layout: file.assume_alac_layout,
                },
                aede_audio::dsd::ListeningRate::from_hz(file.dsd_pcm_rate)
                    .map_err(|_| StreamFailure::SOURCE_CHANGED)?,
            )
            .map_err(|_| StreamFailure::SOURCE_CHANGED)?;
            if current != *file {
                return Err(StreamFailure::SOURCE_CHANGED);
            }
        }
        Ok(self.gain)
    }
}

fn original_programme_peak(
    catalog: &Catalog,
    programme: &[TrackSource],
    options: aede_audio::decode::DecodeOptions,
) -> Option<f64> {
    if options.assume_alac_layout
        || programme.iter().any(|source| {
            source.sacd.is_some()
                || source.image_member.is_some()
                || source.file.properties.codec == "dsd"
        })
    {
        return None;
    }
    programme.iter().try_fold(0_f64, |peak, source| {
        aede_core::playback::preventive::analysis_peak(&catalog.analyses, &source.file)
            .map(|measured| peak.max(measured))
    })
}

/// Resolve complete membership before applying a possibly narrower parental view.
/// A forbidden member refuses preparation; it never creates a partial album.
pub(super) fn references(
    catalog: &Catalog,
    requested: &[EntityRef],
) -> Result<Vec<EntityRef>, StreamFailure> {
    let [reference] = requested else {
        return Err(StreamFailure::INVALID_START);
    };
    let track = reference
        .resolve(catalog)
        .and_then(|id| catalog.track(id))
        .ok_or(StreamFailure::TRACK_NOT_FOUND)?;
    let Some(release) = track.release_id.and_then(|id| catalog.release(id)) else {
        return Ok(requested.to_vec());
    };
    if release.track_ids.is_empty()
        || release.track_ids.len() > 4096
        || !release.track_ids.contains(&track.id)
    {
        return Err(FAILED);
    }
    release
        .track_ids
        .iter()
        .map(|&id| EntityRef::of(catalog, EntityKind::Track, id).ok_or(FAILED))
        .collect()
}

/// The outer handle retains both preparation and production workers on cancellation.
/// The preparation permit belongs to the actual blocking worker until it exits.
pub(super) fn spawn(
    state: &ApiState,
    principal: &auth::Principal,
    sources: Vec<TrackSource>,
    mut settings: ProducerSettings,
    cancelled: Arc<AtomicBool>,
    enabled: bool,
    measure_missing: bool,
) -> (mpsc::Receiver<ProducerEvent>, tokio::task::JoinHandle<()>) {
    if !enabled {
        return spawn_producer(sources, settings, cancelled);
    }
    let (sender, receiver) = mpsc::channel(PRODUCER_EVENTS);
    let state = state.clone();
    let principal = principal.clone();
    let worker = tokio::spawn(async move {
        let result = async {
            let permit = tokio::select! {
                biased;
                _ = cancellation(&cancelled) => return Ok(()),
                result = inspection::playback_read_slot(&state) => result.map_err(|failure| match failure {
                    inspection::PlaybackReadFailure::Busy => BUSY,
                    inspection::PlaybackReadFailure::Shutdown => StreamFailure::SERVER_SHUTDOWN,
                })?,
            };
            if cancelled.load(AtomicOrdering::Acquire) {
                return Ok(());
            }
            let permit = Arc::new(permit);
            let requested = sources
                .iter()
                .map(|source| source.reference.clone())
                .collect::<Vec<_>>();
            let (programme, catalog) = tokio::select! {
                biased;
                _ = cancellation(&cancelled) => return Ok(()),
                result = current_sources_with_album(&state, &requested, true, Some(permit.clone())) => result?,
            };
            if programme.iter().any(|source| {
                source.image_member.as_ref().is_some_and(|member| !member.is_timed())
            }) {
                return Err(FAILED);
            }
            let cue_programme = programme.iter().any(|source| {
                source.image_member.as_ref().is_some_and(aede_core::data_image::Entry::is_timed)
            });
            let native_channels = settings.native_channels;
            let prep_cancelled = cancelled.clone();
            let progress = sender.clone();
            let data_dir = settings.data_dir.clone();
            let options = aede_audio::decode::DecodeOptions {
                assume_alac_layout: settings.assume_alac_layout,
            };
            let rate = aede_audio::dsd::ListeningRate::from_hz(settings.dsd_pcm_rate)
                .map_err(|_| StreamFailure::INVALID_START)?;
            let prepared = tokio::task::spawn_blocking(move || {
                let _permit = permit;
                let started = Instant::now();
                let last_progress = Cell::new(None::<Instant>);
                let last_auth = Cell::new(None::<Instant>);
                let reason = Cell::new(None::<StreamFailure>);
                let shutdown = RefCell::new(state.shutdown.subscribe());
                let current = || -> Result<(), String> {
                    if prep_cancelled.load(AtomicOrdering::Acquire) {
                        return Err(
                            "album normalization preparation was cancelled or expired".into()
                        );
                    }
                    if shutdown.borrow_mut().try_recv().is_ok() {
                        reason.set(Some(StreamFailure::SERVER_SHUTDOWN));
                        return Err("album normalization server is shutting down".into());
                    }
                    if started.elapsed() >= MAX_PREPARATION {
                        reason.set(Some(StreamFailure::SOURCE_UNAVAILABLE));
                        return Err("album normalization preparation expired".into());
                    }
                    if last_auth
                        .get()
                        .is_none_or(|at| at.elapsed() >= AUTH_RECHECK_INTERVAL)
                    {
                        auth::recheck(&state, &principal).map_err(|_| {
                            reason.set(Some(StreamFailure::AUTHENTICATION_EXPIRED));
                            "album normalization authorization expired".to_string()
                        })?;
                        last_auth.set(Some(Instant::now()));
                    }
                    Ok(())
                };
                let advance = || {
                    // Only source/SDK steps call this callback, never writer
                    // waiting or a timer for a stalled decoder/NAS.
                    if last_progress
                        .get()
                        .is_none_or(|at| at.elapsed() >= Duration::from_secs(1))
                    {
                        let _ = progress.try_send(ProducerEvent::Preparing);
                        last_progress.set(Some(Instant::now()));
                    }
                };
                current().map_err(|_| reason.get().unwrap_or(FAILED))?;
                let files = programme.iter().map(|source| {
                    current().map_err(|_| reason.get().unwrap_or(FAILED))?;
                    validate_playback_source(source)?;
                    let file = aede_core::playback::loudness::identity_with_rate(&source.path, source.sacd, options, rate)
                        .map_err(|_| StreamFailure::SOURCE_CHANGED)?;
                    advance();
                    Ok(file)
                }).collect::<Result<Vec<_>, StreamFailure>>()?;
                let mut native_multichannel = false;
                if native_channels {
                    for source in &programme {
                        current().map_err(|_| reason.get().unwrap_or(FAILED))?;
                        let track = aede_core::playback::stream::PcmTrack::open_catalogue_stereo_cancellable(
                            &source.path, source.sacd, source.image_member.as_ref(), options, rate,
                            || current().is_err(),
                        ).map_err(|_| FAILED)?;
                        native_multichannel |= track.source_format().channels() > 2;
                        advance();
                    }
                }
                // The source contains selected PCM intervals. Whole-file loudness
                // and a programme cache keyed only by file paths cannot describe them.
                let mut gain = if cue_programme {
                    None
                } else {
                    let paths = programme
                        .iter()
                        .map(|source| source.path.clone())
                        .collect::<Vec<_>>();
                    let mut normalization =
                        ReadyNormalization::new(&paths, false, Some(&catalog), &data_dir, Mode::Album)
                            .and_then(|ready| {
                                ready.with_selections(
                                    &programme.iter().map(|s| s.sacd).collect::<Vec<_>>(),
                                )
                            })
                            .and_then(|ready| {
                                ready.with_image_members(
                                    &programme
                                        .iter()
                                        .map(|s| s.image_member.clone())
                                        .collect::<Vec<_>>(),
                                )
                            })
                            .and_then(|ready| ready.with_decode_options(options))
                            .and_then(|ready| ready.with_dsd_rate(rate))
                            .map_err(|_| FAILED)?;
                    if measure_missing { normalization
                        .prepare_album_gain(&data_dir, current, advance, || {
                            auth::recheck(&state, &principal).map_err(|_| {
                                reason.set(Some(StreamFailure::AUTHENTICATION_EXPIRED));
                                "album normalization authorization expired before publication".to_string()
                            })?;
                            crate::parental::finish(&state).map_err(|_| {
                                reason.set(Some(StreamFailure::parental("parental_policy_unavailable")));
                                "album normalization parental admission expired before publication".to_string()
                            })
                        }) } else { normalization.reuse_album_gain() }
                        .map_err(|failure| {
                            eprintln!("API album normalization preparation failed: {failure}");
                            if failure.downcast_ref::<std::io::Error>().is_some_and(|error| error.kind() == ErrorKind::WouldBlock) {
                                BUSY
                            } else {
                                reason.get().unwrap_or(FAILED)
                            }
                        })?
                };
                let peak_scope = if native_multichannel {
                    if let Some(plan) = &mut gain {
                        plan.source_peak = original_programme_peak(&catalog, &programme, options);
                        plan.peak_label = if plan.source_peak.is_some() { "measured original programme true peak" } else { "assumed full-scale peak" };
                    }
                    if gain.is_some_and(|plan| plan.source_peak.is_some()) { "original_programme" } else { "unknown_original_programme" }
                } else {
                    "listening_stereo"
                };
                if shutdown.borrow_mut().try_recv().is_ok() {
                    return Err(StreamFailure::SERVER_SHUTDOWN);
                }
                auth::recheck(&state, &principal)
                    .map_err(|_| StreamFailure::AUTHENTICATION_EXPIRED)?;
                let prepared = Prepared {
                    sources: programme,
                    files,
                    gain,
                    peak_scope,
                };
                prepared.gain()?;
                Ok::<_, StreamFailure>(prepared)
            })
            .await
            .map_err(|_| FAILED)??;
            if cancelled.load(AtomicOrdering::Acquire) {
                return Ok(());
            }
            settings.prepared_album = Some(prepared);
            let output = sender.clone();
            let production_cancelled = cancelled.clone();
            let production = tokio::task::spawn_blocking(move || {
                producer::produce(sources, settings, output, production_cancelled)
            })
            .await
            .map_err(|_| FAILED)?;
            match production {
                Ok(()) | Err(ProducerStop::Cancelled) => {}
                Err(ProducerStop::Failed(failure)) => return Err(failure),
            }
            Ok::<_, StreamFailure>(())
        }
        .await;
        if let Err(failure) = result
            && !cancelled.load(AtomicOrdering::Acquire)
        {
            let _ = sender.send(ProducerEvent::Error(failure)).await;
        }
    });
    (receiver, worker)
}

#[cfg(test)]
#[path = "playback_album_normalization_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "playback_album_normalization_multichannel_tests.rs"]
mod multichannel_tests;
