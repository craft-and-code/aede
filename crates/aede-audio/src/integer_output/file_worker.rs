//! One local source epoch; source revalidation and native retirement precede replacement.
use super::*;
fn publish(
    controls: &Controls,
    output: &StreamOutput,
    origin: u64,
    epoch: u64,
    evidence: Option<crate::integrity::SourceReport>,
) -> Result<(), String> {
    let mut snapshot = output.snapshot();
    let position_frames = origin
        .checked_add(snapshot.consumed_frames)
        .ok_or("integer position overflow")?;
    let mut state = controls
        .state
        .lock()
        .map_err(|_| "integer player observation is poisoned")?;
    snapshot.completed = state.output.completed
        || (snapshot.completed
            && !controls.accepting.load(Ordering::Acquire)
            && !controls.cancel.load(Ordering::Acquire));
    *state = FileSnapshot {
        output: snapshot,
        position_frames,
        epoch,
        source_integrity: evidence,
    };
    Ok(())
}
pub(super) fn run(
    path: &Path,
    device: &str,
    settings: Settings,
    info: Info,
    identity: Identity,
    controls: &Controls,
    current: &dyn Fn() -> Result<(), String>,
) -> Result<(), String> {
    run_with(
        Visit {
            path,
            device,
            settings,
            info,
            identity,
        },
        controls,
        current,
        &StreamOutput::open,
    )
}
struct Visit<'a> {
    path: &'a Path,
    device: &'a str,
    settings: Settings,
    info: Info,
    identity: Identity,
}
fn run_with(
    visit: Visit<'_>,
    controls: &Controls,
    current: &dyn Fn() -> Result<(), String>,
    open: &dyn Fn(IntegerPcmFormat, &str, Settings) -> Result<StreamOutput, String>,
) -> Result<(), String> {
    let Visit {
        path,
        device,
        settings,
        info,
        identity,
    } = visit;
    let mut origin = 0;
    let mut epoch = 0u64;
    'visits: loop {
        let request = controls.seek.swap(u64::MAX, Ordering::AcqRel);
        if request != u64::MAX {
            origin = request;
            epoch = epoch.checked_add(1).ok_or("integer epoch overflow")?;
        }
        if controls.cancel.load(Ordering::Acquire) {
            return Ok(());
        }
        current()?;
        identity.check(path)?;
        let mut reader = IntegerFileDecoder::open(path).map_err(|e| e.to_string())?;
        identity.check(path)?;
        if reader.format() != info.format {
            return Err("integer source format changed".into());
        }
        let skipped = match reader.skip_frames(origin, || {
            controls.cancel.load(Ordering::Acquire)
                || controls.seek.load(Ordering::Acquire) != u64::MAX
                || current().is_err()
        }) {
            Ok(value) => value,
            Err(error) => {
                if controls.cancel.load(Ordering::Acquire) {
                    return Ok(());
                }
                current()?;
                if controls.seek.load(Ordering::Acquire) != u64::MAX {
                    continue 'visits;
                }
                return Err(error.to_string());
            }
        };
        if controls.cancel.load(Ordering::Acquire) {
            return Ok(());
        }
        let next = controls.seek.swap(u64::MAX, Ordering::AcqRel);
        if next != u64::MAX {
            origin = next;
            epoch = epoch.checked_add(1).ok_or("integer epoch overflow")?;
            continue;
        }
        if skipped.frames != origin {
            return Err("integer seek extends beyond the source".into());
        }
        // Progressive pre-roll can outlive the file revision checked at open.
        identity.check(path)?;
        let mut output = open(info.format, device, settings)?;
        let channels = usize::from(info.format.channels());
        let mut buffer = vec![0; 4096 * channels];
        let mut eof = false;
        let mut evidence = None;
        let result = (|| {
            loop {
                if controls.cancel.load(Ordering::Acquire) {
                    return Ok(None);
                }
                current()?;
                let seek = controls.seek.swap(u64::MAX, Ordering::AcqRel);
                if seek != u64::MAX {
                    return Ok(Some(seek));
                }
                output.pause(controls.paused.load(Ordering::Acquire));
                if !eof {
                    let frames = reader.read_frames(&mut buffer).map_err(|e| e.to_string())?;
                    if frames == 0 {
                        identity.check(path)?;
                        current()?;
                        evidence = reader.source_integrity();
                        output.finish()?;
                        eof = true;
                    } else {
                        let mut offset = 0;
                        while offset < frames * channels {
                            if controls.cancel.load(Ordering::Acquire) {
                                return Ok(None);
                            }
                            let seek = controls.seek.swap(u64::MAX, Ordering::AcqRel);
                            if seek != u64::MAX {
                                return Ok(Some(seek));
                            }
                            output.pause(controls.paused.load(Ordering::Acquire));
                            offset += output.write(&buffer[offset..frames * channels])?;
                            output.poll_admitted(current)?;
                            publish(controls, &output, origin, epoch, evidence.clone())?;
                            if offset < frames * channels {
                                std::thread::sleep(Duration::from_millis(2));
                            }
                        }
                    }
                }
                let state = output.poll_admitted(current)?;
                publish(controls, &output, origin, epoch, evidence.clone())?;
                if state.completed && try_complete(controls)? {
                    return Ok(None);
                }
                if eof {
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
        })();
        let cleanup = output.close();
        publish(controls, &output, origin, epoch, evidence)?;
        match (result, cleanup) {
            (Ok(Some(next)), Ok(())) => {
                origin = next;
                epoch = epoch.checked_add(1).ok_or("integer epoch overflow")?;
                continue 'visits;
            }
            (Ok(None), Ok(())) => return Ok(()),
            (Err(e), Ok(())) => return Err(e),
            (Ok(_), Err(e)) => return Err(e),
            (Err(e), Err(c)) => return Err(format!("{e}; {c}")),
        }
    }
}

fn try_complete(controls: &Controls) -> Result<bool, String> {
    let _state = controls
        .state
        .lock()
        .map_err(|_| "integer player observation is poisoned")?;
    if controls.seek.load(Ordering::Acquire) != u64::MAX {
        return Ok(false);
    }
    controls.accepting.store(false, Ordering::Release);
    Ok(true)
}

#[cfg(test)]
#[path = "file_tests.rs"]
mod tests;
