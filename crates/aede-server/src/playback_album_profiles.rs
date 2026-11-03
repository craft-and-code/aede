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
            inspection::PlaybackReadFailure::Busy => StreamFailure::STATE_FAILED,
            inspection::PlaybackReadFailure::Shutdown => StreamFailure::SERVER_SHUTDOWN,
        })?;
    let state = state.clone();
    let principal = principal.clone();
    let bindings = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let _guard = aede_core::store_lock::StoreLock::try_acquire(&state.data_dir)
            .map_err(|_| StreamFailure::STATE_FAILED)?;
        auth::recheck(&state, &principal).map_err(|_| StreamFailure::STATE_FAILED)?;
        let data = user::load(&user::user_path(&state.data_dir))
            .map_err(|_| StreamFailure::STATE_FAILED)?
            .unwrap_or_default();
        let bindings = user::AlbumDspBindings::new(&data, &principal.owner);
        auth::recheck(&state, &principal).map_err(|_| StreamFailure::STATE_FAILED)?;
        Ok::<_, StreamFailure>(bindings)
    })
    .await
    .map_err(|_| StreamFailure::STATE_FAILED)??;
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
