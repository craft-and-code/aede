//! Checkpointed whole-library observations; source files and old references are immutable.
use crate::{
    clock,
    integrity_sources::{self, Selection},
    integrity_store::{self, FileState, Observation, PcmIdentity, Run, Store},
    model::{Catalog, EntityKind},
    user::EntityRef,
};
use flaccompagnon_core::hash::{FileDigest, file_digest_cancellable};
use std::{
    collections::BTreeMap,
    path::Path,
    time::{Duration, Instant},
};

/// Explicit check intent, separate from catalogue browsing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Establish references only where none have been retained.
    Missing,
    /// Re-read every selected physical file, regardless of unchanged metadata.
    All,
    /// Continue the captured selection after an interrupted run.
    Resume,
}
/// Exclude overlapping reference checks and restoration without holding the catalogue writer lock.
pub(crate) fn work_lock(data: &Path) -> std::io::Result<crate::store_lock::StoreLock> {
    crate::store_lock::StoreLock::try_acquire(&data.join(".integrity-work"))
}
pub(crate) fn lock(data: &Path) -> Result<crate::store_lock::StoreLock, String> {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match crate::store_lock::StoreLock::try_acquire(data) {
            Ok(lock) => return Ok(lock),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5))
            }
            Err(_) => return Err("integrity checkpoint storage is busy or unavailable".into()),
        }
    }
}
fn legacy_references(catalog: &Catalog, held: &Store) -> BTreeMap<String, Vec<FileDigest>> {
    let mut by_track = BTreeMap::<&str, Vec<&FileDigest>>::new();
    for tracks in held.rip_references.values() {
        for (id, digest) in tracks {
            by_track.entry(id).or_default().push(digest);
        }
    }
    let mut result = BTreeMap::<String, Vec<FileDigest>>::new();
    for track in &catalog.tracks {
        if track.image_member.is_some() || track.sacd.is_some() {
            continue;
        }
        let Some(reference) = EntityRef::of(catalog, EntityKind::Track, track.id) else {
            continue;
        };
        let Some(file) = catalog.file(track.file_id) else {
            continue;
        };
        if let Some(digests) = by_track.get(reference.to_token().as_str()) {
            let values = result.entry(file.path.clone()).or_default();
            for digest in digests {
                if !values.contains(digest) {
                    values.push((*digest).clone());
                }
            }
        }
    }
    result
}
fn observe(
    selection: &Selection,
    path: &Path,
    run: &Run,
    previous: Option<&FileState>,
    legacy: &[FileDigest],
    cancelled: &dyn Fn() -> bool,
) -> Result<FileState, String> {
    let at = clock::now_seconds();
    let mut reference = previous.and_then(|v| v.reference.clone());
    if reference.is_none() && legacy.len() == 1 {
        reference = legacy.first().cloned();
    }
    let mut state = FileState {
        reference,
        reference_at: previous.and_then(|v| v.reference_at),
        last: Observation {
            run: run.id,
            at,
            status: "unreadable".into(),
            digest: None,
            bytes: None,
            stamp: None,
            pcm: None,
            pcm_status: "not_requested".into(),
            reason: None,
        },
    };
    if legacy.len() > 1 && state.reference.is_none() {
        state.last.reason = Some("reference_conflict".into());
        return Ok(state);
    }
    if let Some(status) = selection.unavailable(path) {
        state.last.status = status.into();
        return Ok(state);
    }
    let Ok((before, bytes)) = integrity_sources::snapshot(path) else {
        return Ok(state);
    };
    let digest = match file_digest_cancellable(path, cancelled) {
        Ok(digest) => digest,
        Err(_) if cancelled() => return Err("integrity check cancelled".into()),
        Err(_) => return Ok(state),
    };
    if run.audio {
        match aede_audio::integrity_pcm::inspect(path, cancelled) {
            Ok(pcm) => {
                state.last.pcm = Some(PcmIdentity {
                    sha256: pcm.sha256,
                    sample_rate: pcm.format.sample_rate(),
                    channels: pcm.format.channels(),
                    bits: pcm.format.bits_per_sample(),
                    frames: pcm.frames,
                });
                state.last.pcm_status = "measured".into();
            }
            Err(aede_audio::integrity_pcm::Error::Cancelled) => {
                return Err("integrity check cancelled".into());
            }
            Err(aede_audio::integrity_pcm::Error::Unsupported) => {
                state.last.pcm_status = "unsupported".into()
            }
            Err(_) => state.last.pcm_status = "error".into(),
        }
    }
    if cancelled() {
        return Err("integrity check cancelled".into());
    }
    if integrity_sources::stamp(path).as_ref() != Ok(&before) {
        state.last.reason = Some("source_changed".into());
        state.last.pcm = None;
        state.last.pcm_status = "error".into();
        return Ok(state);
    }
    state.last.status = match &state.reference {
        None => {
            state.reference = Some(digest.clone());
            state.reference_at = Some(at);
            "reference"
        }
        Some(reference) if reference == &digest => "unchanged",
        Some(_) => "changed",
    }
    .into();
    state.last.bytes = Some(bytes);
    state.last.stamp = Some(before);
    state.last.digest = Some(digest);
    Ok(state)
}
fn checkpoint(
    data: &Path,
    working: &Store,
    pending: &mut BTreeMap<String, FileState>,
    run: &Run,
) -> Result<(), String> {
    let _guard = lock(data)?;
    let mut latest = integrity_store::load(data)
        .map_err(|e| e.to_string())?
        .unwrap_or_default();
    latest.legacy_captured |= working.legacy_captured;
    for (album, tracks) in &working.rip_references {
        let destination = latest.rip_references.entry(album.clone()).or_default();
        for (id, digest) in tracks {
            destination
                .entry(id.clone())
                .or_insert_with(|| digest.clone());
        }
    }
    for (path, mut state) in std::mem::take(pending) {
        if let Some(reference) = latest.files.get(&path).and_then(|v| v.reference.as_ref()) {
            state.reference = Some(reference.clone());
            if let Some(actual) = &state.last.digest {
                state.last.status = if actual == reference {
                    "unchanged"
                } else {
                    "changed"
                }
                .into();
            }
        }
        latest.files.insert(path, state);
    }
    if let Some(existing) = latest.runs.iter_mut().find(|r| r.id == run.id) {
        *existing = run.clone();
    } else {
        latest.runs.push(run.clone());
    }
    if latest.runs.len() > 32 {
        latest.runs.drain(..latest.runs.len() - 32);
    }
    integrity_store::save(&latest, data).map_err(|e| e.to_string())
}
/// Run on one worker, checkpoint completed files on cancellation, and reuse only unchanged completed observations when resuming.
pub fn check(
    catalog: &Catalog,
    data: &Path,
    mode: Mode,
    audio: bool,
    cancelled: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(usize, usize),
) -> Result<Run, String> {
    let _work = work_lock(data).map_err(|_| "another integrity check is active")?;
    let mut held = Store::capture(data)
        .map_err(|e| e.to_string())?
        .unwrap_or_default();
    held.legacy_captured = true;
    let selection = Selection::new(catalog, &held)?;
    let mut run = if mode == Mode::Resume {
        let previous = held
            .runs
            .last()
            .ok_or("no interrupted integrity run")?
            .clone();
        if previous.done == previous.total && previous.finished_at.is_some() {
            return Err("integrity run is already complete".into());
        }
        if previous.audio != audio
            || previous.selection
                != integrity_sources::key((selection.revision(audio), previous.only_missing))
        {
            return Err("integrity source selection changed; start a new check".into());
        }
        previous
    } else {
        Run {
            id: (clock::now_nanoseconds() / 1_000_000)
                .max(held.runs.last().map_or(0, |r| r.id.saturating_add(1))),
            selection: integrity_sources::key((selection.revision(audio), mode == Mode::Missing)),
            audio,
            only_missing: mode == Mode::Missing,
            started_at: clock::now_seconds(),
            finished_at: None,
            done: 0,
            total: selection.files.len(),
            cancelled: false,
            counts: BTreeMap::new(),
        }
    };
    run.done = 0;
    run.counts.clear();
    run.finished_at = None;
    run.cancelled = false;
    let legacy = legacy_references(catalog, &held);
    let mut pending = BTreeMap::new();
    let mut last_checkpoint = Instant::now();
    checkpoint(data, &held, &mut pending, &run)?;
    progress(0, run.total);
    for file in &selection.files {
        if cancelled() {
            break;
        }
        let previous = held.files.get(&file.path);
        let status = if run.only_missing
            && previous.is_some_and(|p| {
                p.reference.is_some() && (mode != Mode::Resume || p.last.run != run.id)
            }) {
            "skipped".to_string()
        } else if mode == Mode::Resume
            && previous.is_some_and(|p| {
                let path = Path::new(&file.path);
                p.last.run == run.id
                    && p.last.digest.is_some()
                    && selection.unavailable(path).is_none()
                    && integrity_sources::stamp(path).ok() == p.last.stamp
            })
        {
            previous
                .map(|v| v.last.status.clone())
                .ok_or("missing checkpoint")?
        } else {
            let state = match observe(
                &selection,
                Path::new(&file.path),
                &run,
                previous,
                legacy
                    .get(&file.path)
                    .map(Vec::as_slice)
                    .unwrap_or_default(),
                cancelled,
            ) {
                Ok(state) => state,
                Err(_) if cancelled() => break,
                Err(error) => return Err(error),
            };
            let status = state.last.status.clone();
            pending.insert(file.path.clone(), state.clone());
            held.files.insert(file.path.clone(), state);
            status
        };
        *run.counts.entry(status).or_default() += 1;
        run.done += 1;
        progress(run.done, run.total);
        if pending.len() >= 128 || last_checkpoint.elapsed() >= Duration::from_secs(2) {
            checkpoint(data, &held, &mut pending, &run)?;
            last_checkpoint = Instant::now();
        }
    }
    run.cancelled = run.done < run.total;
    run.finished_at = Some(clock::now_seconds());
    checkpoint(data, &held, &mut pending, &run)?;
    Ok(run)
}

#[cfg(test)]
#[path = "integrity_run_tests.rs"]
mod tests;
