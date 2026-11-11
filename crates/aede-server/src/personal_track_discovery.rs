//! Explain a small catalogue selection with existing credits, works and cached tempos.
use super::*;
use aede_core::model::{CreditAttribute, Track};
use aede_core::sources::Sources;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const PER_KIND: usize = 8;
const TEMPO_WINDOW: f32 = 6.;
type Contributor = (String, String);

#[derive(Default)]
struct Reasons {
    work: Option<String>,
    credit: Option<(String, String)>,
    tempo: Option<(f32, f32)>,
}

struct Credit<'a> {
    key: Contributor,
    name: &'a str,
    kind: EntityKind,
    id: Id,
}

fn credit_roles(role: &str, attributes: &[CreditAttribute]) -> Vec<String> {
    let role = text::normalize(role);
    match role.as_str() {
        "" | "main" | "featured" | "album" => vec![],
        "mixer" | "mixing" => vec!["mix".into()],
        "performer" | "instrument" => {
            // MusicBrainz lists these qualifiers alongside the instruments.
            let instruments: Vec<_> = attributes
                .iter()
                .map(|attribute| text::normalize(&attribute.name))
                .filter(|name| !matches!(name.as_str(), "" | "additional" | "guest" | "solo"))
                .collect();
            if instruments.is_empty() {
                vec![role]
            } else {
                instruments
            }
        }
        _ => vec![role],
    }
}

fn credits<'a>(
    catalog: &'a Catalog,
    links: &'a [aede_core::sources::SourcedCreditLink],
) -> impl Iterator<Item = Credit<'a>> {
    let local = catalog
        .credits
        .iter()
        .filter_map(|credit| Some((credit, catalog.artist(credit.artist_id)?)))
        .flat_map(|(credit, artist)| {
            let identity = artist
                .mbid
                .as_deref()
                .filter(|id| aede_core::musicbrainz::valid_id(id))
                .map_or_else(
                    || format!("local:{}", artist.id),
                    |id| format!("mbid:{}", id.to_ascii_lowercase()),
                );
            credit_roles(&credit.role, &credit.attributes)
                .into_iter()
                .map(move |role| Credit {
                    key: (identity.clone(), role),
                    name: &artist.name,
                    kind: credit.entity_kind,
                    id: credit.entity_id,
                })
        });
    let external = links
        .iter()
        .filter(|link| {
            link.trusted
                && !link.excluded
                && aede_core::musicbrainz::valid_id(&link.credit.artist_mbid)
        })
        .flat_map(|link| {
            let identity = format!("mbid:{}", link.credit.artist_mbid.to_ascii_lowercase());
            credit_roles(&link.credit.role, &link.credit.attributes)
                .into_iter()
                .flat_map(move |role| {
                    let key = (identity.clone(), role);
                    link.applicable_recording_ids.iter().map(move |&id| Credit {
                        key: key.clone(),
                        name: &link.credit.artist_name,
                        kind: EntityKind::Recording,
                        id,
                    })
                })
        });
    local.chain(external)
}

fn credit_tracks(catalog: &Catalog, credit: &Credit<'_>) -> Vec<Id> {
    match credit.kind {
        EntityKind::Track => vec![credit.id],
        EntityKind::Release => catalog
            .release(credit.id)
            .map(|r| r.track_ids.clone())
            .unwrap_or_default(),
        EntityKind::Recording => catalog.tracks_of_recording(credit.id),
        _ => vec![],
    }
}

fn evidence(
    catalog: &Catalog,
    sources: &Sources,
    seed: &Track,
    mut tempo: impl FnMut(&Track) -> Option<f32>,
) -> BTreeMap<Id, Reasons> {
    let mut result = BTreeMap::<Id, Reasons>::new();
    let links = sources.credit_links(catalog);
    let seed_credits: BTreeSet<_> = credits(catalog, &links)
        .filter(|credit| match credit.kind {
            EntityKind::Track => credit.id == seed.id,
            EntityKind::Release => Some(credit.id) == seed.release_id,
            EntityKind::Recording => credit.id == seed.recording_id,
            _ => false,
        })
        .map(|credit| credit.key)
        .collect();
    for credit in credits(catalog, &links).filter(|credit| seed_credits.contains(&credit.key)) {
        let role = &credit.key.1;
        if credit.name.is_empty() {
            continue;
        }
        for id in credit_tracks(catalog, &credit) {
            let candidate = (credit.name.to_owned(), role.clone());
            let reason = &mut result.entry(id).or_default().credit;
            if reason.as_ref().is_none_or(|old| candidate < *old) {
                *reason = Some(candidate);
            }
        }
    }

    let works = sources.work_links(catalog);
    let mut seed_works: BTreeSet<_> = catalog
        .recording(seed.recording_id)
        .into_iter()
        .flat_map(|r| r.work_ids.iter().filter_map(|&id| catalog.work(id)))
        .map(|work| work.mbid.as_str())
        .filter(|id| !id.is_empty())
        .collect();
    seed_works.extend(
        works
            .iter()
            .filter(|link| link.trusted && link.recording_id == seed.recording_id)
            .map(|link| link.work.mbid.as_str())
            .filter(|id| !id.is_empty()),
    );
    let local_works = catalog
        .works
        .iter()
        .filter(|work| seed_works.contains(work.mbid.as_str()))
        .flat_map(|work| {
            work.recording_ids
                .iter()
                .map(|&id| (id, work.title.as_str()))
        });
    let external_works = works
        .iter()
        .filter(|link| link.trusted && seed_works.contains(link.work.mbid.as_str()))
        .map(|link| (link.recording_id, link.work.title.as_str()));
    for (recording, title) in local_works.chain(external_works) {
        for id in catalog.tracks_of_recording(recording) {
            result
                .entry(id)
                .or_default()
                .work
                .get_or_insert_with(|| title.to_owned());
        }
    }

    if catalog.files.len() <= crate::audio_features::MAX_FILES
        && let Some(seed_bpm) = tempo(seed)
    {
        let mut by_file = BTreeMap::new();
        for track in &catalog.tracks {
            if track.recording_id == seed.recording_id {
                continue;
            }
            let bpm = *by_file.entry(track.file_id).or_insert_with(|| tempo(track));
            if let Some(bpm) = bpm.filter(|bpm| (bpm - seed_bpm).abs() <= TEMPO_WINDOW) {
                result.entry(track.id).or_default().tempo = Some((seed_bpm, bpm));
            }
        }
    }
    result
}

fn suggestions(
    catalog: &Catalog,
    sources: &Sources,
    seed: &Track,
    policy: &user::AlbumSelection,
    tempo: impl FnMut(&Track) -> Option<f32>,
) -> Result<Vec<Value>, ApiError> {
    let candidates = evidence(catalog, sources, seed, tempo);
    let mut candidates: Vec<_> = candidates
        .into_iter()
        .filter_map(|(id, reasons)| {
            let track = catalog.track(id)?;
            let reference = EntityRef::of(catalog, EntityKind::Track, id)?;
            (track.recording_id != seed.recording_id && policy.includes(&reference, None))
                .then_some((track, reasons))
        })
        .collect();
    let distance = |reasons: &Reasons| reasons.tempo.map_or(f32::INFINITY, |(a, b)| (a - b).abs());
    candidates.sort_by(|(a, left), (b, right)| {
        (left.work.is_none(), left.credit.is_none())
            .cmp(&(right.work.is_none(), right.credit.is_none()))
            .then_with(|| distance(left).total_cmp(&distance(right)))
            .then_with(|| a.id.cmp(&b.id))
    });
    let mut seen = BTreeSet::new();
    let mut remaining = [PER_KIND; 3];
    let mut rows = Vec::new();
    for (track, reasons) in candidates {
        if seen.contains(&track.recording_id) {
            continue;
        }
        let reason_rows = [
            reasons
                .work
                .map(|title| json!({"kind":"work","title":title})),
            reasons
                .credit
                .map(|(name, role)| json!({"kind":"credit","name":name,"role":role})),
            reasons
                .tempo
                .map(|(seed, bpm)| json!({"kind":"tempo","seed_bpm":seed,"bpm":bpm})),
        ];
        if !reason_rows
            .iter()
            .zip(remaining)
            .any(|(reason, limit)| reason.is_some() && limit > 0)
        {
            continue;
        }
        seen.insert(track.recording_id);
        let mut row = crate::presentation::playback_track_row(catalog, track.id)?;
        let release = track.release_id.and_then(|id| catalog.release(id));
        row["album_title"] = json!(release.map(|r| &r.title));
        row["artist_name"] = json!(
            release
                .and_then(|r| r.album_artist_id)
                .and_then(|id| catalog.artist(id))
                .map(|artist| &artist.name)
        );
        row["duration_ms"] = json!(track.duration_ms);
        row["reasons"] = json!(
            reason_rows
                .into_iter()
                .zip(&mut remaining)
                .filter_map(|(reason, limit)| {
                    if *limit == 0 {
                        return None;
                    }
                    let reason = reason?;
                    *limit -= 1;
                    Some(reason)
                })
                .collect::<Vec<_>>()
        );
        rows.push(row);
    }
    Ok(rows)
}

pub(super) async fn read(
    State(state): State<ApiState>,
    input: Result<Query<RefQuery>, QueryRejection>,
    request: Request,
) -> Result<Json<Value>, ApiError> {
    let owner = PersonalOwner::from_request(&state, &request)?;
    empty_body(&body(request).await?)?;
    let query = parsed_query(input)?;
    bounded_text(&query.reference, "ref", MAX_REFERENCE_BYTES)?;
    spawn_personal(state.inspection_slots.clone(), move || {
        owner.admit(&state, ())?;
        let (guard, catalog, data) = locked_personal(&state)?;
        let id = crate::catalog::filter_reference(&catalog, &query.reference, EntityKind::Track)?;
        let seed = catalog.track(id).ok_or_else(unavailable)?;
        let sources = if parental::filters_artists(&state) {
            // Free-form claims can name artists absent from the restricted graph.
            Sources::default()
        } else {
            inspection::held_sources(&state.data_dir)?
        };
        drop(guard);
        let policy = user::AlbumSelection::new(&data, &owner.id);
        let items = suggestions(&catalog, &sources, seed, &policy, |track| {
            crate::audio_features::track_record(&state, &catalog, track.id)?.tempo_bpm
        })?;
        owner.admit(
            &state,
            Json(json!({"reference": query.reference, "items": items})),
        )
    })?
    .await
    .map_err(|_| unavailable())?
}

#[cfg(test)]
#[path = "personal_track_discovery_tests.rs"]
mod tests;
