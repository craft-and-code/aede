//! Normalization policy shared by local CLI and native PCM playback.

use std::collections::BTreeMap;
use std::error::Error;
use std::path::{Path, PathBuf};

use crate::conclusions::{self, Conclusions};
use crate::model::Catalog;
use crate::playback::loudness::{self, CachedProgramme, CachedTrack, Measurement, ProgrammeFile};
use crate::playback::normalization::{self, Mode as NormalizationMode, Source};
use crate::store_lock::StoreLock;
use crate::tags;

#[path = "gain_plan_ready.rs"]
mod ready;
pub use ready::{LoudnessUpdate, ReadyNormalization};

/// The gain chosen before the DSP enforces output headroom.
#[derive(Clone, Copy)]
pub struct GainPlan {
    /// Requested gain before output headroom is applied.
    pub gain_db: f64,
    /// Linear peak of the unamplified source, when known.
    pub source_peak: Option<f64>,
    /// Origin of the loudness decision.
    pub label: &'static str,
    /// Origin of the peak used for headroom.
    pub peak_label: &'static str,
}

/// Add the private album's intentional offset without changing any measured evidence.
pub fn with_album_profile(
    plan: Option<GainPlan>,
    album: Option<&aede_audio::playback::AlbumProfile>,
) -> Option<GainPlan> {
    album.map_or(plan, |album| {
        let mut plan = plan.unwrap_or(GainPlan {
            gain_db: 0.,
            source_peak: None,
            label: "album DSP",
            peak_label: "assumed full-scale peak",
        });
        plan.gain_db += album.preamp_db();
        Some(plan)
    })
}

fn metadata_plan(selection: normalization::Selection) -> GainPlan {
    let (label, peak_label) = match selection.source {
        Source::ReplayGainTrack => ("ReplayGain track", "ReplayGain peak"),
        Source::ReplayGainAlbum => ("ReplayGain album", "ReplayGain peak"),
        Source::OpusR128Track => ("Opus R128 track", "assumed full-scale peak"),
        Source::OpusR128Album => ("Opus R128 album", "assumed full-scale peak"),
    };
    GainPlan {
        gain_db: selection.gain_db,
        source_peak: selection.source_peak,
        label,
        peak_label,
    }
}

fn measured_plan(measurement: Measurement, album: bool, imported: bool) -> GainPlan {
    GainPlan {
        gain_db: normalization::DEFAULT_TARGET_LUFS - measurement.integrated_lufs,
        source_peak: measurement.true_peak,
        label: if album && imported {
            "FlacCompagnon album"
        } else if album {
            "measured album"
        } else if imported {
            "FlacCompagnon track"
        } else {
            "measured track"
        },
        peak_label: if measurement.true_peak.is_some() {
            "measured true peak"
        } else {
            "assumed full-scale peak"
        },
    }
}

fn is_requested_scope(source: Source, mode: NormalizationMode) -> bool {
    matches!(
        (source, mode),
        (
            Source::ReplayGainTrack | Source::OpusR128Track,
            NormalizationMode::Track
        ) | (
            Source::ReplayGainAlbum | Source::OpusR128Album,
            NormalizationMode::Album
        )
    )
}

fn album_metadata_plan(
    tags: impl IntoIterator<Item = Option<normalization::Selection>>,
) -> Option<GainPlan> {
    let mut tags = tags.into_iter();
    let first = tags.next()??;
    if !is_requested_scope(first.source, NormalizationMode::Album) {
        return None;
    }
    let mut plan = metadata_plan(first);
    let mut maximum_peak = first.source_peak.unwrap_or(1.0);
    let mut all_peaks_known = first.source_peak.is_some();
    for tag in tags {
        let tag = tag?;
        if !is_requested_scope(tag.source, NormalizationMode::Album) || tag.gain_db != plan.gain_db
        {
            return None;
        }
        maximum_peak = maximum_peak.max(tag.source_peak.unwrap_or(1.0));
        all_peaks_known &= tag.source_peak.is_some();
        if tag.source != first.source {
            plan.label = "album tags";
        }
    }
    // Unknown peaks assume full scale. A known overshoot still constrains the
    // programme when another member has no peak evidence.
    plan.source_peak = (all_peaks_known || maximum_peak > 1.0).then_some(maximum_peak);
    plan.peak_label = if plan.source_peak.is_some() {
        "ReplayGain peak"
    } else {
        "assumed full-scale peak"
    };
    Some(plan)
}

fn replace_programme(cache: &mut Conclusions, item: CachedProgramme) {
    cache.loudness_programmes.retain(|cached| {
        cached.listening_stereo != item.listening_stereo
            || cached
                .files
                .iter()
                .map(ProgrammeFile::key)
                .ne(item.files.iter().map(ProgrammeFile::key))
    });
    cache.loudness_programmes.push(item);
}

fn album_groups(
    paths: &[PathBuf],
    is_album: bool,
    catalog: Option<&Catalog>,
    selections: &[Option<crate::sacd::Selection>],
    members: &[Option<crate::data_image::Entry>],
) -> Vec<Vec<usize>> {
    if !is_album {
        return vec![(0..paths.len()).collect()];
    }
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut previous = None;
    for (index, path) in paths.iter().enumerate() {
        let selection = selections.get(index).copied().flatten();
        let member = members
            .get(index)
            .and_then(Option::as_ref)
            .map(|member| member.path.as_str());
        let release = catalog.and_then(|catalog| {
            let path = path.to_str()?;
            catalog.tracks.iter().find_map(|track| {
                // Plain paths keep whole-file grouping; selected programmes bind their coordinates.
                if (selection.is_some() || member.is_some())
                    && (track.sacd != selection || track.image_member.as_deref() != member)
                {
                    return None;
                }
                (catalog.file(track.file_id)?.path == path)
                    .then_some(track.release_id)
                    .flatten()
            })
        });
        if groups.is_empty() || (index > 0 && release != previous) {
            groups.push(Vec::new());
        }
        if let Some(group) = groups.last_mut() {
            group.push(index);
        }
        previous = release;
    }
    groups
}

/// Explicitly premeasure and cache an ordered playback selection.
/// This blocking preparation can decode every missing track or whole album.
/// Interactive CLI and native PCM playback use [`ReadyNormalization`].
pub fn plan_normalization(
    paths: &[PathBuf],
    is_album: bool,
    catalog: Option<&Catalog>,
    directory: &Path,
    mode: NormalizationMode,
) -> Result<Vec<Option<GainPlan>>, Box<dyn Error>> {
    let mut plans = vec![None; paths.len()];
    if mode == NormalizationMode::Off {
        return Ok(plans);
    }
    let identities = paths
        .iter()
        .map(|path| loudness::identity(path))
        .collect::<Result<Vec<_>, _>>()?;
    let tags = paths
        .iter()
        .map(|path| tags::read(path))
        .collect::<Result<Vec<_>, _>>()?;
    let metadata = tags
        .iter()
        .map(|raw| {
            if mode == NormalizationMode::Album {
                normalization::select_album_raw(raw, normalization::DEFAULT_TARGET_LUFS)
            } else {
                normalization::select_raw(raw, mode, normalization::DEFAULT_TARGET_LUFS)
            }
        })
        .collect::<Result<Vec<_>, _>>()?;
    let cache_path = conclusions::conclusions_path(directory);
    let cache = conclusions::load(&cache_path)?.unwrap_or_default();
    let mut new_tracks: BTreeMap<String, CachedTrack> = BTreeMap::new();
    let mut new_programmes = Vec::new();
    if mode == NormalizationMode::Track {
        for (index, file) in identities.iter().enumerate() {
            if let Some(gain) = metadata[index].filter(|gain| is_requested_scope(gain.source, mode))
            {
                plans[index] = Some(metadata_plan(gain));
                continue;
            }
            let imported = loudness::from_flaccompagnon(&cache.analyses, file).or_else(|| {
                catalog.and_then(|catalog| loudness::from_flaccompagnon(&catalog.analyses, file))
            });
            let measurement = if let Some(measurement) = imported {
                Some(measurement)
            } else if let Some(cached) = new_tracks
                .get(&file.path)
                .or_else(|| cache.loudness_tracks.get(&file.path))
                .filter(|cached| cached.matches(file))
            {
                cached.measurement
            } else {
                let measured = loudness::measure_track(&paths[index])?;
                new_tracks.insert(
                    file.path.clone(),
                    CachedTrack {
                        size: file.size,
                        mtime: file.mtime,
                        mtime_subseconds: file.mtime_subseconds,
                        file_revision: file.file_revision.clone(),
                        measurement: measured,
                    },
                );
                measured
            };
            plans[index] = measurement
                .map(|value| measured_plan(value, false, imported.is_some()))
                .or_else(|| metadata[index].map(metadata_plan));
        }
    } else {
        for group in album_groups(paths, is_album, catalog, &[], &[]) {
            let imported_files = group
                .iter()
                .map(|&i| identities[i].clone())
                .collect::<Vec<_>>();
            let imported = super::album_report::preferred(&cache.analyses, &imported_files)
                .or_else(|| {
                    catalog
                        .and_then(|c| super::album_report::preferred(&c.analyses, &imported_files))
                });
            if let Some(value) = imported {
                for &i in &group {
                    plans[i] = value.map(|value| measured_plan(value, true, true));
                }
                continue;
            }
            if let Some(plan) = album_metadata_plan(group.iter().map(|&index| metadata[index])) {
                for &index in &group {
                    plans[index] = Some(plan);
                }
                continue;
            }
            let files = group
                .iter()
                .map(|&index| identities[index].clone())
                .collect::<Vec<ProgrammeFile>>();
            let measurement = if let Some(cached) = cache
                .loudness_programmes
                .iter()
                .find(|cached| cached.files == files && !cached.listening_stereo)
            {
                cached.measurement
            } else {
                let paths = group
                    .iter()
                    .map(|&index| paths[index].as_path())
                    .collect::<Vec<_>>();
                let measured = loudness::measure_programme(&paths)?;
                new_programmes.push(CachedProgramme {
                    listening_stereo: false,
                    files,
                    measurement: measured,
                });
                measured
            };
            for &index in &group {
                plans[index] = measurement.map(|value| measured_plan(value, true, false));
            }
        }
    }
    if !new_tracks.is_empty() || !new_programmes.is_empty() {
        let _lock = StoreLock::acquire(directory)?;
        for (path, cached) in &new_tracks {
            if !cached.matches(&loudness::identity(Path::new(path))?) {
                return Err("audio file changed before its loudness could be cached".into());
            }
        }
        for item in &new_programmes {
            for file in &item.files {
                if loudness::identity(Path::new(&file.path))? != *file {
                    return Err("audio file changed before its loudness could be cached".into());
                }
            }
        }
        let mut current = conclusions::load(&cache_path)?
            .unwrap_or_else(|| catalog.map(Conclusions::from_catalog).unwrap_or_default());
        current.loudness_tracks.extend(new_tracks);
        for item in new_programmes {
            replace_programme(&mut current, item);
        }
        conclusions::save(&current, &cache_path)?;
    }
    Ok(plans)
}
