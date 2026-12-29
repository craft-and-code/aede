//! Opt-in native transport controls and private, acknowledged resume checkpoints.

use std::collections::BTreeMap;
use std::sync::Arc;

use super::*;
use aede_core::user::{PlaybackEntry, PlaybackSettings, PlaybackSource, PlaybackState};

#[path = "playback_interactive_store.rs"]
mod checkpoint;
use checkpoint::{ProfileLease, Snapshot, Writer, persist_snapshot, read_profile};

const MAX_ACTIONS: usize = 128;
const MAX_LISTENS: usize = 256;
const MAX_SEEK_POSITION_MS: u64 = 24 * 60 * 60 * 1_000;
const MAX_EXACT_INTEGER: u64 = (1u64 << 53) - 1;

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum Frame {
    Ack {
        epoch: u64,
        frames: u64,
    },
    Seek {
        epoch: u64,
        frames: u64,
        #[serde(default, deserialize_with = "non_null_field")]
        position_ms: Option<u64>,
        #[serde(default, deserialize_with = "non_null_field")]
        position_samples: Option<u64>,
    },
    EditQueue {
        epoch: u64,
        frames: u64,
        revision: u64,
        items: Vec<Item>,
    },
    Stop {
        epoch: u64,
        frames: u64,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Item {
    occurrence: Option<u64>,
    track: Option<String>,
}

pub(super) enum Control {
    Seek(u64),
    SeekSamples {
        position: u64,
        source_index: Option<usize>,
    },
    Edit {
        revision: u64,
        items: Vec<Item>,
    },
    Stop,
}

pub(super) enum Incoming {
    Continue,
    Closed,
    Control(Control),
}

pub(super) struct Epoch {
    number: u64,
    dsd_output: DsdOutput,
    position_samples: Option<u64>,
    entries: Vec<PlaybackEntry>,
    base: PlaybackState,
    sender: Option<mpsc::Sender<Snapshot>>,
    failed: Arc<AtomicBool>,
}

impl Epoch {
    pub(super) fn checkpoint_failed(&self) -> bool {
        self.failed.load(AtomicOrdering::Acquire)
    }

    fn snapshot(
        &self,
        timeline: &ListeningTimeline,
        consumed: u64,
        seek_index: Option<usize>,
    ) -> PlaybackState {
        let mut snapshot = self.base.clone();
        if let Some((index, position, at_end)) = timeline.cursor(consumed) {
            let next = seek_index.unwrap_or(index + usize::from(at_end));
            snapshot.current_occurrence = self.entries.get(next).map(|entry| entry.occurrence);
            snapshot.position_ms = if next == index { position } else { 0 };
        }
        snapshot.settings.sample_rate = timeline.output_rate().or(snapshot.settings.sample_rate);
        snapshot.updated_at = clock::now_seconds();
        snapshot
    }

    pub(super) fn checkpoint(&self, timeline: &ListeningTimeline, consumed: u64) {
        if let Some(sender) = &self.sender {
            // One pending periodic write is enough. A final/control write is
            // awaited separately and always follows any queued periodic write.
            let _ = sender.try_send(Snapshot {
                state: self.snapshot(timeline, consumed, None),
                expected_revision: self.base.revision,
                reply: None,
            });
        }
    }
}

pub(super) async fn send_stream_json(
    socket: &mut WebSocket,
    value: &impl Serialize,
    epoch: Option<&Epoch>,
) -> Result<(), ()> {
    let Some(epoch) = epoch else {
        return send_json(socket, value).await;
    };
    let mut value = serde_json::to_value(value).map_err(|_| ())?;
    let object = value.as_object_mut().ok_or(())?;
    object.insert("epoch".into(), epoch.number.into());
    object.insert("revision".into(), epoch.base.revision.into());
    if let Some(index) = object.get("index").and_then(serde_json::Value::as_u64) {
        let entry = usize::try_from(index)
            .ok()
            .and_then(|index| epoch.entries.get(index))
            .ok_or(())?;
        object.insert("occurrence".into(), entry.occurrence.into());
    }
    send_json(socket, value).await
}

pub(super) async fn receive(
    socket: &mut WebSocket,
    acknowledgements: &mut Acknowledgements,
    epoch: Option<&Epoch>,
) -> Result<Incoming, StreamFailure> {
    let Some(epoch) = epoch else {
        return receive_ack(socket, acknowledgements).await.map(|open| {
            if open {
                Incoming::Continue
            } else {
                Incoming::Closed
            }
        });
    };
    let Some(message) = socket.recv().await else {
        return Ok(Incoming::Closed);
    };
    match message.map_err(|_| StreamFailure::STREAM_FAILED)? {
        Message::Text(input) => {
            let frame: Frame =
                serde_json::from_str(&input).map_err(|_| StreamFailure::INVALID_CONTROL)?;
            let (number, frames, control) = match frame {
                Frame::Ack { epoch, frames } => (epoch, frames, None),
                Frame::Seek {
                    epoch,
                    frames,
                    position_ms: Some(position),
                    position_samples: None,
                } if position <= MAX_SEEK_POSITION_MS => {
                    (epoch, frames, Some(Control::Seek(position)))
                }
                Frame::Seek {
                    epoch: number,
                    frames,
                    position_ms: None,
                    position_samples: Some(position),
                } if epoch.dsd_output == DsdOutput::Dop => (
                    number,
                    frames,
                    Some(Control::SeekSamples {
                        position,
                        source_index: None,
                    }),
                ),
                Frame::Seek { .. } => return Err(StreamFailure::INVALID_SEEK),
                Frame::EditQueue {
                    epoch,
                    frames,
                    revision,
                    items,
                } if items.len() <= MAX_QUEUE_TRACKS => {
                    (epoch, frames, Some(Control::Edit { revision, items }))
                }
                Frame::EditQueue { .. } => return Err(StreamFailure::INVALID_CONTROL),
                Frame::Stop { epoch, frames } => (epoch, frames, Some(Control::Stop)),
            };
            if number != epoch.number {
                return Err(StreamFailure::INVALID_CONTROL);
            }
            acknowledgements.acknowledge(frames, Instant::now())?;
            Ok(control.map_or(Incoming::Continue, Incoming::Control))
        }
        Message::Ping(payload) => {
            events::send_message(socket, Message::Pong(payload))
                .await
                .map_err(|_| StreamFailure::STREAM_FAILED)?;
            Ok(Incoming::Continue)
        }
        Message::Pong(_) => Ok(Incoming::Continue),
        Message::Close(_) => Ok(Incoming::Closed),
        Message::Binary(_) => Err(StreamFailure::INVALID_CONTROL),
    }
}

fn entry(source: &TrackSource, occurrence: u64) -> PlaybackEntry {
    PlaybackEntry {
        occurrence,
        track: source.reference.clone(),
        cue_frames: source
            .image_member
            .as_ref()
            .and_then(aede_core::data_image::Entry::cue_frames),
        source: PlaybackSource {
            size: source.file.size,
            mtime: source.file.mtime,
            mtime_ns: Some(source.mtime_subseconds),
        },
    }
}

fn source_matches(entry: &PlaybackEntry, source: &TrackSource) -> bool {
    entry.track == source.reference
        && entry.cue_frames
            == source
                .image_member
                .as_ref()
                .and_then(aede_core::data_image::Entry::cue_frames)
        && entry.source.size == source.file.size
        && entry.source.mtime == source.file.mtime
        && entry.source.mtime_ns == Some(source.mtime_subseconds)
}

fn sources_match(entries: &[PlaybackEntry], sources: &[TrackSource]) -> bool {
    entries.len() == sources.len()
        && entries
            .iter()
            .zip(sources)
            .all(|(entry, source)| source_matches(entry, source))
}

async fn validate_sources(
    state: &ApiState,
    sources: Vec<TrackSource>,
) -> Result<Vec<TrackSource>, StreamFailure> {
    if sources.is_empty() {
        return Ok(sources);
    }
    let mut shutdown = state.shutdown.subscribe();
    let mut worker = tokio::task::spawn_blocking(move || {
        sources.iter().try_for_each(validate_playback_source)?;
        Ok::<_, StreamFailure>(sources)
    });
    tokio::select! {
        biased;
        _ = shutdown.recv() => {
            worker.abort();
            Err(StreamFailure::SERVER_SHUTDOWN)
        }
        checked = &mut worker => checked.map_err(|_| StreamFailure::STATE_FAILED)?,
    }
}

async fn initial_state(
    state: &ApiState,
    captured: &auth::Principal,
    start: &Start,
) -> Result<PlaybackState, StreamFailure> {
    if start
        .profile
        .as_deref()
        .is_some_and(|profile| !user::valid_playback_profile(profile))
    {
        return Err(StreamFailure::INVALID_START);
    }
    let previous = if let Some(profile) = &start.profile {
        let state = state.clone();
        let captured = captured.clone();
        let profile = profile.clone();
        tokio::task::spawn_blocking(move || read_profile(&state, &captured, &profile))
            .await
            .map_err(|_| StreamFailure::STATE_FAILED)??
    } else {
        None
    };
    let references = if start.resume {
        previous
            .as_ref()
            .ok_or(StreamFailure::STATE_FAILED)?
            .entries
            .iter()
            .map(|entry| entry.track.clone())
            .collect()
    } else {
        start.references.clone()
    };
    let (sources, _) = current_sources(state, &references).await?;
    let sources = validate_sources(state, sources).await?;
    let mut snapshot = if start.resume {
        let previous = previous.clone().ok_or(StreamFailure::STATE_FAILED)?;
        if !sources_match(&previous.entries, &sources) {
            return Err(StreamFailure::SOURCE_CHANGED);
        }
        previous
    } else {
        PlaybackState {
            owner: captured.owner.clone(),
            profile: start.profile.clone().unwrap_or_else(|| "volatile".into()),
            session_id: String::new(),
            revision: 1,
            entries: sources
                .iter()
                .enumerate()
                .map(|(index, source)| entry(source, index as u64 + 1))
                .collect(),
            current_occurrence: Some(1),
            position_ms: 0,
            settings: PlaybackSettings {
                album_dsp: start.album_dsp != AlbumDelivery::Off,
                dsd_pcm_rate: start.dsd_pcm_rate,
                assume_alac_layout: start.assume_alac_layout,
                normalize: start.normalize,
                sample_rate: start.output_rate,
                pcm_window_ms: start.pcm_window_ms,
                bass_db: start.tone.bass_db() as f32,
                treble_db: start.tone.treble_db() as f32,
            },
            updated_at: clock::now_seconds(),
        }
    };
    snapshot.revision = previous
        .as_ref()
        .map_or(Some(1), |state| state.revision.checked_add(1))
        .filter(|revision| *revision <= MAX_EXACT_INTEGER)
        .ok_or(StreamFailure::STATE_FAILED)?;
    snapshot.session_id =
        aede_core::accounts::random_token().map_err(|_| StreamFailure::STATE_FAILED)?;
    snapshot.updated_at = clock::now_seconds();
    if start.profile.is_some() {
        let state = state.clone();
        let captured = captured.clone();
        let initial = snapshot.clone();
        tokio::task::spawn_blocking(move || {
            persist_snapshot(
                &state,
                &captured,
                initial,
                previous
                    .as_ref()
                    .map(|state| (state.session_id.as_str(), state.revision)),
            )
        })
        .await
        .map_err(|_| StreamFailure::STATE_FAILED)??;
    }
    Ok(snapshot)
}

async fn reset_ack(
    socket: &mut WebSocket,
    state: &ApiState,
    captured: &auth::Principal,
    shutdown: &mut crate::shutdown::Receiver,
    epoch: u64,
) -> Result<(), StreamFailure> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct ResetAck {
        #[serde(rename = "type")]
        kind: String,
        epoch: u64,
    }
    let deadline = tokio::time::sleep(START_TIMEOUT);
    tokio::pin!(deadline);
    let mut authorization = tokio::time::interval(AUTH_RECHECK_INTERVAL);
    loop {
        tokio::select! {
            _ = &mut deadline => return Err(StreamFailure::ACK_TIMEOUT),
            _ = shutdown.recv() => return Err(StreamFailure::SERVER_SHUTDOWN),
            _ = authorization.tick() => {
                authorized(state, captured, false, shutdown).await?;
            }
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Text(input))) => {
                    let ack: ResetAck = serde_json::from_str(&input).map_err(|_| StreamFailure::INVALID_CONTROL)?;
                    if ack.kind != "reset_ack" || ack.epoch != epoch { return Err(StreamFailure::INVALID_CONTROL) }
                    authorized(state, captured, true, shutdown).await?;
                    return Ok(());
                }
                Some(Ok(Message::Ping(payload))) => { events::send_message(socket,Message::Pong(payload)).await.map_err(|_|StreamFailure::STREAM_FAILED)?; }
                Some(Ok(Message::Pong(_))) => {}
                _ => return Err(StreamFailure::STREAM_FAILED),
            }
        }
    }
}

struct Announcement {
    epoch: u64,
    reset: bool,
    position_samples: Option<u64>,
}

async fn announce(
    socket: &mut WebSocket,
    state: &ApiState,
    captured: &auth::Principal,
    shutdown: &mut crate::shutdown::Receiver,
    snapshot: &PlaybackState,
    announcement: Announcement,
) -> Result<(), StreamFailure> {
    // Source/checkpoint preparation may have yielded to logout or revocation,
    // including when a volatile queue has no authenticated checkpoint write.
    authorized(state, captured, false, shutdown).await?;
    let items: Vec<_> = snapshot.entries.iter().map(|entry| serde_json::json!({"occurrence":entry.occurrence,"track":entry.track.to_token()})).collect();
    let mut frame = serde_json::json!({
        "type":if announcement.reset {"reset"} else {"queue"},
        "epoch":announcement.epoch,"revision":snapshot.revision,
        "items":items,"current_occurrence":snapshot.current_occurrence,"position_ms":snapshot.position_ms
    });
    if let Some(position) = announcement.position_samples {
        frame["position_samples"] = position.into();
    }
    send_json(socket, frame)
        .await
        .map_err(|_| StreamFailure::STREAM_FAILED)
}

fn selected_index(snapshot: &PlaybackState) -> Option<usize> {
    snapshot.current_occurrence.and_then(|id| {
        snapshot
            .entries
            .iter()
            .position(|entry| entry.occurrence == id)
    })
}

async fn edit(
    state: &ApiState,
    snapshot: &mut PlaybackState,
    revision: u64,
    items: Vec<Item>,
    next_id: &mut u64,
) -> Result<(), StreamFailure> {
    if revision != snapshot.revision {
        return Err(StreamFailure::INVALID_CONTROL);
    }
    let prefix = selected_index(snapshot).map_or(snapshot.entries.len(), |index| index + 1);
    let length = prefix + items.len();
    if length > MAX_QUEUE_TRACKS {
        return Err(StreamFailure::INVALID_CONTROL);
    }
    // The wider PCM window is admitted for a single source. Checkpoints
    // written before this check can still keep or shorten an existing tail.
    if snapshot.settings.pcm_window_ms != PlaybackSettings::DEFAULT_PCM_WINDOW_MS
        && length > snapshot.entries.len().max(1)
    {
        return Err(StreamFailure::INVALID_CONTROL);
    }
    let mut references = Vec::with_capacity(items.len());
    let mut planned = Vec::with_capacity(items.len());
    let mut seen = BTreeSet::new();
    let mut next = *next_id;
    for item in items {
        match (item.occurrence, item.track) {
            (Some(id), None) if seen.insert(id) => {
                let entry = snapshot.entries[prefix..]
                    .iter()
                    .find(|entry| entry.occurrence == id)
                    .ok_or(StreamFailure::INVALID_CONTROL)?;
                references.push(entry.track.clone());
                planned.push((id, Some(entry)));
            }
            (None, Some(track)) => {
                let reference = EntityRef::parse_token(&track)
                    .filter(|reference| reference.kind == EntityKind::Track)
                    .ok_or(StreamFailure::INVALID_CONTROL)?;
                next = next
                    .checked_add(1)
                    .filter(|id| *id <= MAX_EXACT_INTEGER)
                    .ok_or(StreamFailure::INVALID_CONTROL)?;
                references.push(reference);
                planned.push((next, None));
            }
            _ => return Err(StreamFailure::INVALID_CONTROL),
        }
    }
    let mut future = Vec::with_capacity(planned.len());
    if !references.is_empty() {
        let (sources, _) = current_sources(state, &references).await?;
        if sources.len() != planned.len() {
            return Err(StreamFailure::TRACK_NOT_FOUND);
        }
        for ((id, retained), source) in planned.into_iter().zip(&sources) {
            match retained {
                Some(saved) if source_matches(saved, source) => future.push(saved.clone()),
                Some(_) => return Err(StreamFailure::SOURCE_CHANGED),
                None => future.push(entry(source, id)),
            }
        }
        validate_sources(state, sources).await?;
    }
    if snapshot.current_occurrence.is_none() {
        snapshot.current_occurrence = future.first().map(|entry| entry.occurrence);
        snapshot.position_ms = 0;
    }
    snapshot.entries.truncate(prefix);
    snapshot.entries.extend(future);
    *next_id = next;
    Ok(())
}

struct Visit {
    order: usize,
    frames: u64,
    sample_rate: u32,
    occurrence: u64,
    listen: history::Listened,
    moved: bool,
}

fn accumulate(
    visits: &mut BTreeMap<u64, Visit>,
    epoch: &Epoch,
    timeline: &ListeningTimeline,
    consumed: u64,
    sources: &[TrackSource],
    moved: &BTreeSet<u64>,
) -> Result<(), StreamFailure> {
    for (listen, frames, sample_rate) in timeline.acknowledged(consumed, sources) {
        let id = epoch
            .entries
            .get(listen.index)
            .ok_or(StreamFailure::STREAM_FAILED)?
            .occurrence;
        if let Some(visit) = visits.get_mut(&id) {
            if visit.sample_rate != sample_rate {
                return Err(StreamFailure::STREAM_FAILED);
            }
            visit.frames = visit
                .frames
                .checked_add(frames)
                .ok_or(StreamFailure::STREAM_FAILED)?;
            visit.listen.ms_played = frames_to_milliseconds(visit.frames, sample_rate);
            visit.listen.position_ms = listen.position_ms;
            visit.listen.heard.extend_from_slice(&listen.heard);
            visit.listen.end_us = listen.end_us.or(visit.listen.end_us);
            visit.moved |= moved.contains(&id);
            // An edit restart continues one visit from its consumed cursor.
            visit.listen.completed = !visit.moved && listen.completed;
        } else {
            if visits.len() >= MAX_LISTENS {
                return Err(StreamFailure::INVALID_CONTROL);
            }
            let mut listen = listen;
            let was_moved = moved.contains(&id) || epoch.base.position_ms > 0 && listen.index == 0;
            listen.completed &= !was_moved;
            visits.insert(
                id,
                Visit {
                    order: visits.len(),
                    frames,
                    sample_rate,
                    occurrence: id,
                    listen,
                    moved: was_moved,
                },
            );
        }
    }
    Ok(())
}

pub(super) async fn run(
    mut socket: WebSocket,
    state: ApiState,
    captured: auth::Principal,
    permit: tokio::sync::OwnedSemaphorePermit,
    mut shutdown: crate::shutdown::Receiver,
    mut start: Start,
) {
    start.queue = true;
    let lease = match start.profile.as_deref() {
        Some(profile) => match ProfileLease::acquire(&state, &captured.owner, profile) {
            Ok(lease) => Some(lease),
            Err(failure) => {
                send_failure(&mut socket, failure, &mut shutdown).await;
                return;
            }
        },
        None => None,
    };
    let mut snapshot = match initial_state(&state, &captured, &start).await {
        Ok(initial) => initial,
        Err(failure) => {
            send_failure(&mut socket, failure, &mut shutdown).await;
            return;
        }
    };
    let writer = start
        .profile
        .as_ref()
        .map(|_| Writer::spawn(state.clone(), captured.clone()));
    let mut number = 0;
    let mut next_id = snapshot
        .entries
        .iter()
        .map(|entry| entry.occurrence)
        .max()
        .unwrap_or(0);
    let mut visits = BTreeMap::new();
    let mut moved = BTreeSet::new();
    let mut position_samples = (start.dsd_output == DsdOutput::Dop).then_some(0);
    let mut failure = announce(
        &mut socket,
        &state,
        &captured,
        &mut shutdown,
        &snapshot,
        Announcement {
            epoch: number,
            reset: false,
            position_samples,
        },
    )
    .await
    .err();
    let mut final_worker = None;
    let mut completed = false;
    let mut actions = 0;
    if start.resume {
        start.album_dsp = if snapshot.settings.album_dsp {
            AlbumDelivery::Server
        } else {
            AlbumDelivery::Off
        };
    }
    let mut seek_backup: Option<(PlaybackState, Option<u64>)> = None;
    while failure.is_none() {
        let Some(index) = selected_index(&snapshot) else {
            completed = true;
            break;
        };
        let entries = snapshot.entries[index..].to_vec();
        let references: Vec<_> = entries.iter().map(|entry| entry.track.clone()).collect();
        let (sources, catalog) =
            match album_profiles::sources(&state, &references, &captured, &start).await {
                Ok(value) => value,
                Err(error) => {
                    failure = Some(error);
                    break;
                }
            };
        if !sources_match(&entries, &sources) {
            failure = Some(StreamFailure::SOURCE_CHANGED);
            break;
        }
        start.assume_alac_layout = snapshot.settings.assume_alac_layout;
        start.dsd_pcm_rate = snapshot.settings.dsd_pcm_rate;
        start.normalize = snapshot.settings.normalize;
        start.pcm_window_ms = snapshot.settings.pcm_window_ms;
        start.output_rate = if start.dsd_output == DsdOutput::Dop || start.integer_pcm {
            None
        } else {
            snapshot.settings.sample_rate
        };
        start.tone = match ToneControls::new(
            f64::from(snapshot.settings.bass_db),
            f64::from(snapshot.settings.treble_db),
        ) {
            Ok(tone) => tone,
            Err(_) => {
                failure = Some(StreamFailure::STATE_FAILED);
                break;
            }
        };
        let mut settings = settings(catalog, state.data_dir.clone(), &start);
        album_profiles::configure(&mut settings, &sources);
        settings.transport_epoch = number;
        settings.first_position_ms = snapshot.position_ms;
        settings.first_position_samples = position_samples;
        let epoch = Epoch {
            number,
            dsd_output: start.dsd_output,
            position_samples,
            entries,
            base: snapshot.clone(),
            sender: writer.as_ref().map(|writer| writer.sender.clone()),
            failed: writer.as_ref().map_or_else(
                || Arc::new(AtomicBool::new(false)),
                |writer| writer.failed.clone(),
            ),
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        let (mut receiver, mut worker) = album_normalization::spawn(
            &state,
            &captured,
            sources.clone(),
            settings,
            cancelled.clone(),
            start.prepare_album_normalization,
            start.measure_album_normalization,
        );
        let mut timeline = ListeningTimeline::default();
        let end = drive(
            &mut socket,
            &state,
            &captured,
            &mut receiver,
            &mut shutdown,
            &sources,
            DriveMode {
                album_preparation: start.prepare_album_normalization,
                queue: true,
                interactive: Some(&epoch),
                #[cfg(test)]
                check_authorization_on_tick: true,
            },
            &mut timeline,
        )
        .await;
        cancelled.store(true, AtomicOrdering::Release);
        drop(receiver);
        let worker_done = worker_finished(&mut worker).await;
        if let Err(error) = accumulate(
            &mut visits,
            &epoch,
            &timeline,
            end.acknowledged_frames,
            &sources,
            &moved,
        ) {
            failure = Some(error)
        }
        // The last original word can reach the driver before native drain
        // completes. A DoP seek reports that full count while retiring output;
        // it still targets this visit, rather than the successor of its EOF.
        let seek_index = match end.control.as_ref() {
            Some(Control::SeekSamples { source_index, .. }) => *source_index,
            _ => None,
        };
        let pcm_seek_occurrence = if matches!(end.control.as_ref(), Some(Control::Seek(_))) {
            timeline
                .pcm_seek_source_index(end.acknowledged_frames)
                .and_then(|index| epoch.entries.get(index))
                .map(|entry| entry.occurrence)
        } else {
            None
        };
        let acknowledged_samples = timeline
            .original_cursor(end.acknowledged_frames, seek_index)
            .or(epoch.position_samples);
        (snapshot, position_samples) = if end.sample_rate.is_none() {
            seek_backup.take().unwrap_or_else(|| {
                (
                    epoch.snapshot(&timeline, end.acknowledged_frames, seek_index),
                    acknowledged_samples,
                )
            })
        } else {
            // A format can be published before the client consumes any PCM.
            // Keep the durable cursor until consumption or an acknowledged EOF.
            if writer.is_none() || end.acknowledged_frames > 0 || end.completed {
                seek_backup = None;
            }
            (
                epoch.snapshot(&timeline, end.acknowledged_frames, seek_index),
                acknowledged_samples,
            )
        };
        snapshot.settings.sample_rate = end.sample_rate.or(snapshot.settings.sample_rate);
        if end.completed {
            snapshot.current_occurrence = None;
            snapshot.position_ms = 0;
            completed = true
        }
        if !worker_done {
            final_worker = Some(worker);
            failure = Some(StreamFailure::STREAM_FAILED);
            break;
        }
        if failure.is_some() {
            break;
        }
        if let Some(control) = end.control {
            actions += 1;
            if actions > MAX_ACTIONS {
                failure = Some(StreamFailure::INVALID_CONTROL);
                break;
            }
            if matches!(control, Control::Stop) {
                break;
            }
            let previous_revision = snapshot.revision;
            let next_revision = match previous_revision
                .checked_add(1)
                .filter(|revision| *revision <= MAX_EXACT_INTEGER)
            {
                Some(revision) => revision,
                None => {
                    failure = Some(StreamFailure::INVALID_CONTROL);
                    break;
                }
            };
            match control {
                Control::Stop => break,
                Control::Seek(position) | Control::SeekSamples { position, .. } => {
                    let Some(id) = pcm_seek_occurrence.or(snapshot.current_occurrence) else {
                        failure = Some(StreamFailure::INVALID_SEEK);
                        break;
                    };
                    // Attribute the seek to history only when accumulate sees
                    // newly acknowledged programme frames for this occurrence.
                    moved.insert(id);
                    seek_backup.get_or_insert_with(|| (snapshot.clone(), position_samples));
                    snapshot.current_occurrence = Some(id);
                    if matches!(control, Control::SeekSamples { .. }) {
                        // Exact DSD cursor stays process-local; persistent
                        // PCM checkpoint schemas are never repurposed.
                        let Some(source_rate) =
                            end.sample_rate.and_then(|rate| rate.checked_mul(16))
                        else {
                            failure = Some(StreamFailure::STREAM_FAILED);
                            break;
                        };
                        snapshot.position_ms = frames_to_milliseconds(position, source_rate);
                        position_samples = Some(position);
                    } else {
                        snapshot.position_ms = position;
                        position_samples = None;
                    }
                }
                Control::Edit { revision, items } => {
                    if start.client_dsp
                        || start.album_dsp == AlbumDelivery::Client
                        || start.integer_pcm
                        || start.native_channels
                    {
                        failure = Some(StreamFailure::INVALID_CONTROL);
                        break;
                    }
                    if let Err(error) =
                        edit(&state, &mut snapshot, revision, items, &mut next_id).await
                    {
                        failure = Some(error);
                        break;
                    }
                    if let Some((confirmed, _)) = &mut seek_backup {
                        // The tail edit is independent of the pending seek.
                        if let Some(index) = selected_index(&snapshot)
                            && selected_index(confirmed).unwrap_or(confirmed.entries.len()) > index
                        {
                            // A seek at the join can target the preceding track
                            // while the confirmed cursor already marks the future tail.
                            confirmed.current_occurrence = snapshot
                                .entries
                                .get(index + 1)
                                .map(|entry| entry.occurrence);
                            confirmed.position_ms = 0;
                        }
                        confirmed.entries.clone_from(&snapshot.entries);
                        confirmed.updated_at = snapshot.updated_at;
                    }
                }
            }
            snapshot.revision = next_revision;
            if let Some(writer) = &writer {
                let mut published = seek_backup
                    .as_ref()
                    .map_or_else(|| snapshot.clone(), |(snapshot, _)| snapshot.clone());
                published.revision = snapshot.revision;
                if let Some(backup) = &mut seek_backup {
                    backup.0.revision = snapshot.revision;
                }
                if let Err(error) = writer.save(published, previous_revision).await {
                    failure = Some(error);
                    break;
                }
            }
            number += 1;
            if let Err(error) = announce(
                &mut socket,
                &state,
                &captured,
                &mut shutdown,
                &snapshot,
                Announcement {
                    epoch: number,
                    reset: true,
                    position_samples,
                },
            )
            .await
            {
                failure = Some(error);
                break;
            }
            if let Err(error) =
                reset_ack(&mut socket, &state, &captured, &mut shutdown, number).await
            {
                failure = Some(error);
                break;
            }
        } else {
            failure = end.failure;
            break;
        }
    }
    if let Some((confirmed, _)) = seek_backup.take() {
        snapshot = confirmed;
    }
    // Saving a resume point is independent of listening history and never
    // fills in frames that the client did not acknowledge.
    if let Some(writer) = &writer
        && let Err(error) = writer.save(snapshot.clone(), snapshot.revision).await
        && failure.is_none()
    {
        failure = Some(error);
    }
    if start.dsd_output == DsdOutput::Dop && !completed {
        // Retain consumed duration and coverage. Confirming the source end
        // also requires the DoP client's final ACK after native cleanup.
        for visit in visits.values_mut() {
            visit.listen.completed = false;
            visit.listen.end_us = None;
        }
    }
    let mut ordered_visits: Vec<_> = visits
        .values()
        .filter(|visit| {
            visit.listen.ms_played > 0 || visit.listen.heard.iter().any(|span| span[1] > span[0])
        })
        .collect();
    ordered_visits.sort_by_key(|visit| visit.order);
    let listens: Vec<_> = ordered_visits
        .iter()
        .enumerate()
        .map(|(index, visit)| {
            let mut listen = visit.listen.clone();
            listen.index = index;
            listen
        })
        .collect();
    let record = (!listens.is_empty()).then(|| ListenRecord {
        state: state.clone(),
        captured: captured.clone(),
        listens: listens.clone(),
    });
    let mut writer_worker = writer.map(|writer| {
        drop(writer.sender);
        writer.worker
    });
    let writer_done = if let Some(worker) = &mut writer_worker {
        worker_finished(worker).await
    } else {
        true
    };
    let (recorded, permit) = if final_worker.is_some() || !writer_done {
        let deferred_worker = final_worker;
        let deferred_writer = writer_worker;
        tokio::spawn(async move {
            let _permit = permit;
            let _lease = lease;
            if let Some(worker) = deferred_worker {
                let _ = worker.await;
            }
            if let Some(worker) = deferred_writer {
                let _ = worker.await;
            }
            if let Some(record) = record {
                let _ = tokio::task::spawn_blocking(move || record.persist()).await;
            }
        });
        (Err(StreamFailure::HISTORY_FAILED), None)
    } else {
        drop(lease);
        match record {
            Some(record) => record_listen(record, permit).await,
            None => (Ok(HistoryOutcome::default()), Some(permit)),
        }
    };
    match recorded {
        Ok(outcome) => {
            for (_, visit) in ordered_visits.iter().enumerate().filter(|(index, visit)| {
                visit.listen.ms_played > 0 && outcome.saved.contains(index)
            }) {
                if send_json(&mut socket,serde_json::json!({"type":"recorded","occurrence":visit.occurrence,"track":visit.listen.source.reference.to_token(),"ms_played":visit.listen.ms_played,"completed":visit.listen.completed})).await.is_err(){break}
            }
            if outcome.failed && failure.is_none() {
                failure = Some(StreamFailure::HISTORY_SOURCE)
            }
        }
        Err(error) => {
            if failure.is_none() {
                failure = Some(error)
            }
        }
    }
    if let Some(failure) = failure {
        send_failure(&mut socket, failure, &mut shutdown).await;
    } else {
        let _=send_json(&mut socket,serde_json::json!({"type":"saved","profile":start.profile,"revision":snapshot.revision,"completed":completed})).await;
        send_close(&mut socket).await;
    }
    drop(permit);
}

#[cfg(test)]
#[path = "playback_interactive_tests.rs"]
mod tests;
