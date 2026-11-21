//! Compare two admitted editions using the same catalog snapshot.
use super::*;
use aede_core::model::{Release, Track};
use aede_core::user::preferred_editions;
use std::collections::HashMap;

const MAX_EDITION_TRACKS: usize = 4096;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Parameters {
    #[serde(rename = "ref")]
    reference: String,
    edition: String,
}

pub(super) async fn read(
    State(state): State<ApiState>,
    query: Result<Query<Parameters>, QueryRejection>,
) -> Result<Json<Value>, ApiError> {
    let Query(query) = query.map_err(|error| invalid_query(error.body_text()))?;
    bounded_text(&query.reference, "ref", MAX_REFERENCE_BYTES)?;
    bounded_text(&query.edition, "edition", MAX_REFERENCE_BYTES)?;
    inspection::inspect(state, move |state| {
        let guard = state.catalog.blocking_read();
        let catalog = guard.as_ref().ok_or_else(unavailable)?;
        let left = catalog::filter_reference(catalog, &query.reference, EntityKind::Release)?;
        let right = catalog::filter_reference(catalog, &query.edition, EntityKind::Release)?;
        let anchor = EntityRef::of(catalog, EntityKind::Release, left).ok_or_else(unavailable)?;
        if left == right
            || !preferred_editions::editions(catalog, &anchor)
                .map_err(invalid_query)?
                .iter()
                .any(|reference| reference.resolve(catalog) == Some(right))
        {
            return Err(invalid_query(
                "choose two distinct editions of the same release group",
            ));
        }
        let left = catalog.release(left).ok_or_else(unavailable)?;
        let right = catalog.release(right).ok_or_else(unavailable)?;
        let result = comparison(catalog, left, right, !parental::filters_catalogue(state))?;
        parental::confirm(state)?;
        Ok(result)
    })
    .await
}

fn tracks<'a>(catalog: &'a Catalog, release: &Release) -> Result<Vec<&'a Track>, ApiError> {
    if release.track_ids.len() > MAX_EDITION_TRACKS {
        return Err(invalid_query("an edition has more than 4096 tracks"));
    }
    release
        .track_ids
        .iter()
        .map(|id| catalog.track(*id).ok_or_else(unavailable))
        .collect()
}

fn recording_counts(catalog: &Catalog, tracks: &[&Track]) -> HashMap<Id, (usize, usize)> {
    let mut counts = HashMap::new();
    for (index, track) in tracks.iter().enumerate() {
        if catalog
            .recording(track.recording_id)
            .and_then(|recording| recording.mbid.as_deref())
            .is_some_and(|id| !id.trim().is_empty())
        {
            counts.entry(track.recording_id).or_insert((0, index)).0 += 1;
        }
    }
    counts
}

fn track_row(track: &Track, index: usize) -> Value {
    json!({"title":track.title,"disc_no":track.disc_no,"track_no":track.track_no,
        "album_position":index + 1,"duration_ms":track.duration_ms})
}

fn align_remaining<K: Eq + std::hash::Hash>(
    left: &[&Track],
    right: &[&Track],
    aligned: &mut [Option<usize>],
    used: &mut [bool],
    key: impl Fn(&Track) -> Option<K>,
) {
    let mut candidates = HashMap::new();
    for (index, track) in right.iter().enumerate().filter(|(i, _)| !used[*i]) {
        if let Some(key) = key(track) {
            candidates
                .entry(key)
                .and_modify(|slot| *slot = None)
                .or_insert(Some(index));
        }
    }
    let mut left_counts = HashMap::new();
    for (index, track) in left.iter().enumerate() {
        if aligned[index].is_none()
            && let Some(key) = key(track)
        {
            *left_counts.entry(key).or_insert(0usize) += 1;
        }
    }
    for (index, track) in left.iter().enumerate() {
        if aligned[index].is_none()
            && let Some(key) = key(track)
            && left_counts.get(&key) == Some(&1)
            && let Some(Some(position)) = candidates.get(&key)
        {
            aligned[index] = Some(*position);
            used[*position] = true;
        }
    }
}

fn comparison(
    catalog: &Catalog,
    left: &Release,
    right: &Release,
    complete: bool,
) -> Result<Value, ApiError> {
    let left_tracks = tracks(catalog, left)?;
    let right_tracks = tracks(catalog, right)?;
    let left_counts = recording_counts(catalog, &left_tracks);
    let right_counts = recording_counts(catalog, &right_tracks);
    let mut aligned_right = vec![None; left_tracks.len()];
    let mut used = vec![false; right_tracks.len()];
    for (position, track) in right_tracks.iter().enumerate() {
        if let (Some((1, left_position)), Some((1, _))) = (
            left_counts.get(&track.recording_id),
            right_counts.get(&track.recording_id),
        ) {
            aligned_right[*left_position] = Some(position);
            used[position] = true;
        }
    }
    // Within two admitted editions this is a presentation comparison, not a claim
    // that equal titles/slots identify the same MusicBrainz recording.
    align_remaining(
        &left_tracks,
        &right_tracks,
        &mut aligned_right,
        &mut used,
        |track| {
            let title = aede_core::text::normalize(&track.title);
            (!title.is_empty()).then_some((track.disc_no.unwrap_or(1), title))
        },
    );
    align_remaining(
        &left_tracks,
        &right_tracks,
        &mut aligned_right,
        &mut used,
        |track| {
            track
                .track_no
                .filter(|n| *n > 0)
                .map(|n| (track.disc_no.unwrap_or(1), n))
        },
    );
    let mut right_only = (0..right_tracks.len())
        .filter(|&position| !used[position])
        .peekable();
    let mut rows = Vec::with_capacity(left_tracks.len() + right_tracks.len());
    for (index, track) in left_tracks.iter().enumerate() {
        let matched = aligned_right[index].map_or(Value::Null, |position| {
            while let Some(earlier) = right_only.next_if(|earlier| *earlier < position) {
                rows.push([Value::Null, track_row(right_tracks[earlier], earlier)]);
            }
            track_row(right_tracks[position], position)
        });
        rows.push([track_row(track, index), matched]);
    }
    for index in right_only {
        rows.push([Value::Null, track_row(right_tracks[index], index)]);
    }
    let records = analysis_coverage::records_by_path(catalog);
    Ok(
        json!({"editions":[summary(catalog, left, &left_tracks, &records, complete)?,
        summary(catalog, right, &right_tracks, &records, complete)?],"rows":rows}),
    )
}

fn summary(
    catalog: &Catalog,
    release: &Release,
    tracks: &[&Track],
    records: &analysis_coverage::RecordsByPath<'_>,
    complete: bool,
) -> Result<Value, ApiError> {
    let mut current = 0;
    let mut formats = BTreeSet::new();
    for track in tracks {
        let file = catalog.file_of_track(track).ok_or_else(unavailable)?;
        let properties = &file.properties;
        let (container, codec, rate, depth) = source_format(properties);
        formats.insert((
            container.to_owned(),
            codec.to_owned(),
            rate,
            depth,
            properties.channels,
        ));
        if track.sacd.is_none()
            && track.image_member.is_none()
            && analysis_coverage::status(&file, records.get(file.path.as_str())) == "current"
        {
            current += 1;
        }
    }
    let formats: Vec<_> = formats.into_iter().map(|(container, codec, rate, depth, channels)| {
        json!({"container":container,"codec":codec,"sample_rate":rate,"bit_depth":depth,"channels":channels})
    }).collect();
    // A filtered view cannot claim a complete programme even if a subset has a report.
    let measurement = complete
        .then(|| aede_core::playback::loudness::retained_album_measurement(catalog, release))
        .flatten();
    Ok(
        json!({"reference":reference_of(catalog, EntityKind::Release, release.id)?,
        "formats":formats,"current":current,"total":tracks.len(),
        "loudness_lufs":measurement.map(|value|value.integrated_lufs),
        "true_peak_dbtp":measurement.and_then(|value|value.true_peak).filter(|peak|*peak>0.0).map(|peak|20.0*peak.log10())}),
    )
}

#[cfg(test)]
#[path = "presentation_edition_comparison_tests.rs"]
mod tests;
