//! Conservative comparisons from distinct cached originals. Missing evidence is neutral.
use super::*;
use crate::audio_features::{InputIdentity, load, original_matches};

#[derive(Default)]
pub(super) struct Sample {
    centroid: f32,
    rolloff: f32,
    tempo: f32,
}
impl Sample {
    pub(super) fn near(&self, other: &Self) -> bool {
        let close = |x: f32, y: f32| x.min(y) > 0. && x.max(y) <= x.min(y) * 1.2;
        close(self.centroid, other.centroid)
            && close(self.rolloff, other.rolloff)
            && (self.tempo - other.tempo).abs() <= 10.
    }
}

pub(super) fn sample(catalog: &Catalog, p: &Profile, root: &Path) -> Option<Sample> {
    let mut result = Sample::default();
    let mut count = 0;
    let mut seen = BTreeSet::new();
    let files = p
        .albums
        .values()
        .flatten()
        .filter_map(|&id| catalog.track(id))
        .filter_map(|t| catalog.file(t.file_id))
        .filter(|file| file.sacd.is_none() && file.data_image.is_none() && seen.insert(file.id));
    for file in files.take(6) {
        let Some(&nanos) = catalog.file_mtime_subseconds.get(&file.path) else {
            continue;
        };
        let input = InputIdentity {
            path: file.path.clone(),
            size: file.size,
            modified: file.mtime,
            nanos,
        };
        let record = match load(root, &input) {
            Ok(Some(record)) => record,
            Ok(None) => continue,
            Err(error) => {
                eprintln!("artist discovery: {error}");
                continue;
            }
        };
        let f = record.features;
        if let Some(tempo) = f.tempo_bpm
            && f.periodicity.is_some_and(|p| p >= 0.65)
            && original_matches(&input)
        {
            result.tempo += tempo;
            result.centroid += f.centroid_hz.mean;
            result.rolloff += f.rolloff_hz.mean;
            count += 1;
        }
    }
    if count < 2 {
        return None;
    }
    result.tempo /= count as f32;
    result.centroid /= count as f32;
    result.rolloff /= count as f32;
    Some(result)
}
