//! Bounded, account-scoped candidates remain in memory until an explicit review.
use super::*;
use aede_core::coverart::Kind;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

const MAX_CANDIDATES: usize = 4;
const CANDIDATE_TTL_SECONDS: u32 = 600;
const CANDIDATE_TTL: Duration = Duration::from_secs(CANDIDATE_TTL_SECONDS as u64);

pub(crate) struct Candidate {
    id: String,
    actor: String,
    reference: EntityRef,
    family: String,
    identity: Identity,
    logo: Logo,
    created: Instant,
}
#[derive(Default)]
pub(crate) struct Candidates(VecDeque<Candidate>);
impl Candidates {
    fn purge(&mut self) {
        self.0.retain(|row| row.created.elapsed() < CANDIDATE_TTL);
    }
    #[cfg(any(feature = "fetch", test))]
    fn stage(
        &mut self,
        actor: &str,
        reference: &EntityRef,
        family: &str,
        identity: Identity,
        logo: Logo,
    ) -> Result<UpdateResult, ApiError> {
        let image = aede_core::coverart::render_image(logo.bytes(), Some(256))
            .map_err(|_| invalid_image())?;
        if image.bytes.len() > 192 * 1024 {
            return Err(invalid_image());
        }
        let id = aede_core::accounts::random_token().map_err(|_| storage_error())?;
        let result = UpdateResult::Candidate {
            candidate: id.clone(),
            preview: DiscogsPreview {
                mime: if image.format == "png" {
                    "image/png"
                } else {
                    "image/jpeg"
                },
                bytes: image.bytes,
                ttl_seconds: CANDIDATE_TTL_SECONDS,
            },
            origin: logo.origin.clone(),
        };
        self.purge();
        while self.0.len() >= MAX_CANDIDATES {
            self.0.pop_front();
        }
        self.0.push_back(Candidate {
            id,
            actor: actor.into(),
            reference: reference.clone(),
            family: family.into(),
            identity,
            logo,
            created: Instant::now(),
        });
        Ok(result)
    }
    fn restore(&mut self, candidate: Candidate) {
        self.purge();
        if candidate.created.elapsed() >= CANDIDATE_TTL {
            return;
        }
        // A failed confirmation must keep the original creation order.
        let index = self
            .0
            .partition_point(|row| row.created <= candidate.created);
        self.0.insert(index, candidate);
        if self.0.len() > MAX_CANDIDATES {
            self.0.pop_front();
        }
    }
    fn take(
        &mut self,
        actor: &str,
        reference: &EntityRef,
        family: &str,
        id: &str,
    ) -> Result<Candidate, ApiError> {
        self.purge();
        let index = self
            .0
            .iter()
            .position(|row| {
                row.id == id
                    && row.actor == actor
                    && row.reference == *reference
                    && row.family == family
            })
            .ok_or_else(|| {
                error(
                    StatusCode::GONE,
                    "artwork_candidate_expired",
                    "artwork candidate expired; search again",
                )
            })?;
        self.0.remove(index).ok_or_else(storage_error)
    }
}
fn family(update: &Update, reference: &EntityRef) -> Result<&'static str, ApiError> {
    match (reference.kind, update.kind.as_deref().unwrap_or("logo")) {
        (EntityKind::Artist | EntityKind::Label, "logo") => Ok("logo"),
        (EntityKind::Artist, "portrait") => Ok("portrait"),
        (EntityKind::Artist, "banner") => Ok("banner"),
        (EntityKind::Artist, "background") => Ok("background"),
        _ => Err(invalid_image()),
    }
}
pub(super) fn run(
    state: &ApiState,
    access: &auth::SocketIdentity,
    actor: &str,
    reference: &EntityRef,
    update: Update,
) -> Result<Option<UpdateResult>, ApiError> {
    let family = family(&update, reference)?;
    if (!update.discogs_fallback && update.discogs_image)
        || (update.discogs_fallback && reference.kind != EntityKind::Label)
    {
        return Err(invalid_query(
            "Discogs preview flags require an explicit label fallback",
        ));
    }
    if update.bytes.is_some() {
        return Err(invalid_image());
    }
    auth::confirm_access(state, access)?;
    if let Some(id) = update.candidate.as_deref() {
        if update.preview
            || update.accept.is_none()
            || id.len() != 64
            || update.discogs_fallback
            || update.discogs_image
        {
            return Err(invalid_image());
        }
        #[cfg(feature = "fetch")]
        if update.discogs_token.is_some() || update.service_keys.is_some() {
            return Err(invalid_image());
        }
        let candidate = state
            .artwork_candidates
            .lock()
            .map_err(|_| storage_error())?
            .take(actor, reference, family, id)?;
        if update.accept == Some(false) {
            return Ok(None);
        }
        let result = publish(
            state,
            access,
            reference,
            family,
            &candidate.identity,
            &candidate.logo,
        );
        if result.is_err() {
            state
                .artwork_candidates
                .lock()
                .map_err(|_| storage_error())?
                .restore(candidate);
        }
        return result;
    }
    if !update.preview || update.accept.is_some() {
        return Err(invalid_image());
    }
    #[cfg(not(feature = "fetch"))]
    {
        Err(error(
            StatusCode::NOT_IMPLEMENTED,
            "artwork_review_unavailable",
            "artwork preview requires a fetch-enabled engine",
        ))
    }
    #[cfg(feature = "fetch")]
    {
        let requested_token = checked_discogs_token(&update, reference)?;
        if update
            .service_keys
            .as_ref()
            .is_some_and(|keys| !keys.valid() || keys.acoustid.is_some())
        {
            return Err(invalid_query("invalid Fanart.tv application key"));
        }
        let (identity, _) = target(state, reference)?;
        let key = update
            .service_keys
            .and_then(|keys| keys.fanarttv)
            .or_else(aede_core::fanarttv::key);
        // Across all preview routes, fixed-provider discovery keeps its own request pacing.
        static SEARCH: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _search = SEARCH.try_lock().map_err(|_| inspection::busy())?;
        let search = identity
            .fetch_artwork(family, key.as_deref())
            .map_err(|_| {
                error(
                    StatusCode::BAD_GATEWAY,
                    "artwork_provider_failed",
                    "artwork provider unavailable; retry later",
                )
            })?;
        let logo = match search {
            SearchResult::Logo(logo) => logo,
            SearchResult::DiscogsPage(id) if update.discogs_fallback && update.discogs_image => {
                let Some(token) = requested_token.or_else(|| {
                    std::env::var("AEDE_DISCOGS_TOKEN")
                        .ok()
                        .filter(|value| !value.trim().is_empty())
                }) else {
                    return Ok(Some(UpdateResult::Discogs {
                        discogs_url: aede_core::discogs::label_url(id),
                        preview: None,
                        discogs_status: Some("token_required"),
                    }));
                };
                match aede_core::discogs::download_label_image(id, token.trim()) {
                    Ok(Some(image)) => {
                        Logo::discogs(id, &image.bytes).map_err(|_| invalid_image())?
                    }
                    result => {
                        let (_, status) = discogs_preview_result(result);
                        return Ok(Some(UpdateResult::Discogs {
                            discogs_url: aede_core::discogs::label_url(id),
                            preview: None,
                            discogs_status: status,
                        }));
                    }
                }
            }
            SearchResult::DiscogsPage(id) if update.discogs_fallback => {
                return Ok(Some(UpdateResult::Discogs {
                    discogs_url: aede_core::discogs::label_url(id),
                    preview: None,
                    discogs_status: None,
                }));
            }
            _ => return Ok(None),
        };
        auth::confirm_access(state, access)?;
        if target(state, reference)?.0 != identity {
            return Err(invalid_query("artwork identity changed; search again"));
        }
        state
            .artwork_candidates
            .lock()
            .map_err(|_| storage_error())?
            .stage(actor, reference, family, identity, logo)
            .map(Some)
    }
}
fn publish(
    state: &ApiState,
    access: &auth::SocketIdentity,
    reference: &EntityRef,
    family: &str,
    identity: &Identity,
    logo: &Logo,
) -> Result<Option<UpdateResult>, ApiError> {
    let _lock = StoreLock::try_acquire(&state.data_dir)
        .map_err(|_| error(StatusCode::CONFLICT, "store_busy", "Aede data is busy"))?;
    auth::confirm_access(state, access)?;
    let (latest, existing) = target(state, reference)?;
    if latest != *identity {
        return Err(invalid_query("artwork identity changed; search again"));
    }
    if reference.kind == EntityKind::Label {
        if existing.is_some()
            || !logo
                .publish(&state.data_dir, identity)
                .map_err(|_| storage_error())?
        {
            return Err(error(
                StatusCode::CONFLICT,
                "artwork_exists",
                "an image already exists",
            ));
        }
    } else {
        let kind = match family {
            "portrait" => Kind::Artist,
            "background" => Kind::Background,
            "banner" => Kind::Banner,
            _ => Kind::Logo,
        };
        crate::artwork::import::publish(state, reference, kind, logo.bytes(), Some(&logo.origin))?;
    }
    state.artwork_revision.fetch_add(1, Ordering::Release);
    let _ = state
        .events
        .send(CatalogEvent::CatalogChanged { scanned_at: None });
    Ok(Some(UpdateResult::Saved(logo.origin.clone())))
}

#[cfg(test)]
#[path = "artwork_review_tests.rs"]
mod tests;
