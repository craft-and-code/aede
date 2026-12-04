//! Capture owner-specific corrections only for a processing route, once per prepared epoch.
use super::*;
pub(super) async fn sources(
    state: &ApiState,
    references: &[EntityRef],
    principal: &auth::Principal,
    start: &Start,
) -> Result<(Vec<TrackSource>, Catalog), StreamFailure> {
    let (mut sources, catalog) = current_sources(state, references).await?;
    if start.integer_pcm
        || start.dsd_output != DsdOutput::Pcm
        || start.album_dsp == AlbumDelivery::Off
    {
        return Ok((sources, catalog));
    }
    let permit = inspection::playback_read_slot(state)
        .await
        .map_err(|failure| match failure {
            inspection::PlaybackReadFailure::Busy => StreamFailure::ALBUM_PROFILE_BUSY,
            inspection::PlaybackReadFailure::Shutdown => StreamFailure::SERVER_SHUTDOWN,
        })?;
    let mut shutdown = state.shutdown.subscribe();
    let state = state.clone();
    let principal = principal.clone();
    let mut worker = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let _guard =
            playback_read_lock(&state.data_dir, AUTH_CHECK_TIMEOUT).map_err(|failure| {
                if failure.kind() == ErrorKind::WouldBlock {
                    if state.jobs.enrichment_running() {
                        StreamFailure::ENRICHMENT_PLAYBACK_BUSY
                    } else {
                        StreamFailure::ALBUM_PROFILE_BUSY
                    }
                } else {
                    eprintln!("API album DSP profile lock failed: {failure}");
                    StreamFailure::ALBUM_PROFILE_UNAVAILABLE
                }
            })?;
        if state.shutdown.subscribe().try_recv().is_ok() {
            return Err(StreamFailure::SERVER_SHUTDOWN);
        }
        auth::recheck(&state, &principal).map_err(|_| StreamFailure::AUTHENTICATION_EXPIRED)?;
        let data = user::load(&user::user_path(&state.data_dir))
            .map_err(|failure| {
                eprintln!("API album DSP profile read failed: {failure}");
                StreamFailure::ALBUM_PROFILE_UNAVAILABLE
            })?
            .unwrap_or_default();
        let bindings = user::AlbumDspBindings::new(&data, &principal.owner);
        auth::recheck(&state, &principal).map_err(|_| StreamFailure::AUTHENTICATION_EXPIRED)?;
        Ok::<_, StreamFailure>(bindings)
    });
    let bindings = tokio::select! {
        biased;
        _ = shutdown.recv() => {
            // Queued work can be cancelled; a running reader retains its permit.
            worker.abort();
            return Err(StreamFailure::SERVER_SHUTDOWN);
        },
        result = &mut worker => result
            .map_err(|_| StreamFailure::ALBUM_PROFILE_UNAVAILABLE)??,
    };
    for source in &mut sources {
        source.album_dsp = bindings.for_album(source.album.as_ref());
    }
    Ok((sources, catalog))
}

#[cfg(test)]
#[path = "playback_album_profiles_tests.rs"]
mod tests;

/// Preserve the legacy path without an active binding; only an opted-in client receives raw DSP PCM.
pub(super) fn configure(settings: &mut ProducerSettings, sources: &[TrackSource]) {
    settings.client_dsp |= settings.album_client
        && sources.iter().any(|source| {
            source
                .album_dsp
                .as_ref()
                .is_some_and(|profile| profile.active())
        });
}
