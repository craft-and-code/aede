//! Account source projections use a private artist identity base, never a second graph read.
use super::*;
use aede_core::credit_artists::CreditArtists;
use aede_core::sources::{Facts, Sources};
use std::collections::BTreeSet;

/// Only artist endpoints are retained. This is not a renderable catalogue or
/// a source of tracks; the complete graph is already borrowed when captured.
pub(super) struct ArtistIdentities {
    catalog: Catalog,
    blocked: BTreeSet<Id>,
}

pub(super) fn capture(state: &ApiState, full: &Catalog) -> Result<(), ApiError> {
    let Some(scope) = state
        .parental_scope
        .as_ref()
        .filter(|scope| scope.policy.enabled && !scope.policy.blocked_artists.is_empty())
    else {
        return Ok(());
    };
    let blocked: BTreeSet<_> = scope
        .policy
        .blocked_artists
        .iter()
        .filter_map(|token| EntityRef::parse_token(token)?.resolve(full))
        .collect();
    let identities = scope.source_artists.get_or_init(|| ArtistIdentities {
        catalog: Catalog {
            artists: full.artists.clone(),
            ..Default::default()
        },
        blocked: blocked.clone(),
    });
    if identities.blocked != blocked
        || identities.catalog.artists.len() != full.artists.len()
        || identities
            .catalog
            .artists
            .iter()
            .zip(&full.artists)
            .any(|(held, current)| {
                held.id != current.id
                    || held.key != current.key
                    || held.mbid != current.mbid
                    || held.name != current.name
                    || held.aliases != current.aliases
            })
    {
        return Err(error(
            StatusCode::CONFLICT,
            "catalog_changed",
            "the library changed; refresh the view",
        ));
    }
    Ok(())
}

/// Remove proven blocked artist endpoints from this read's source copy. Raw
/// names/prose, the retained stores and the musical scope of each claim stay intact.
pub(crate) fn project(state: &ApiState, mut held: Sources) -> Result<Sources, ApiError> {
    let Some(scope) = state
        .parental_scope
        .as_ref()
        .filter(|scope| scope.policy.enabled && !scope.policy.blocked_artists.is_empty())
    else {
        return Ok(held);
    };
    let identities = scope.source_artists.get().ok_or_else(unavailable)?;
    if identities.blocked.is_empty() {
        return Ok(held);
    }
    // Reuse the exact Core policy with the current source receipts/reviews,
    // including verified aliases and its refusal of ambiguous destinations.
    let artists = CreditArtists::new(&identities.catalog, &held);
    let visible_credit = |credit: &aede_core::sources::CreditLink| {
        artists
            .credit(credit)
            .is_none_or(|id| !identities.blocked.contains(&id))
    };
    for record in &mut held.records {
        match &mut record.facts {
            Facts::Track(facts) => {
                facts.credits.retain(visible_credit);
                for work in &mut facts.works {
                    work.credits.retain(visible_credit);
                }
            }
            Facts::Release(facts) => facts.credits.retain(visible_credit),
            Facts::Artist(facts) => facts.members.retain(|member| {
                let id = if aede_core::musicbrainz::valid_id(&member.mbid) {
                    artists.exact(&member.mbid)
                } else {
                    EntityRef::new(EntityKind::Artist, format!("mbid:{}", member.mbid))
                        .resolve(&identities.catalog)
                };
                id.is_none_or(|id| !identities.blocked.contains(&id))
            }),
            _ => {}
        }
    }
    Ok(held)
}
