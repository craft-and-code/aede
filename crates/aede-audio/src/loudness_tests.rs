use super::*;
use crate::{
    playback::{Normalization, PlaybackProfile, SourceGain},
    test_support::Wave,
};
use std::{cell::Cell, path::PathBuf, sync::Arc};
fn wave(rate: u32, amplitude: f64, seconds: f64) -> Wave {
    let samples: Vec<_> = (0..(rate as f64 * seconds) as usize)
        .map(|n| amplitude * (std::f64::consts::TAU * 1000. * n as f64 / rate as f64).sin())
        .collect();
    let wave = Wave::new_f64(&samples, 1);
    let mut bytes = std::fs::read(&wave.0).unwrap();
    bytes[24..28].copy_from_slice(&rate.to_le_bytes());
    bytes[28..32].copy_from_slice(&(rate * 4).to_le_bytes());
    std::fs::write(&wave.0, bytes).unwrap();
    wave
}
#[cfg(unix)]
#[test]
fn restoring_mtime_after_a_same_size_audio_edit_invalidates_album_evidence() {
    let original = wave(48000, 0.1, 1.);
    let replacement = wave(48000, 0.5, 1.);
    let paths = [original.0.clone()];
    let modified = std::fs::metadata(&original.0).unwrap().modified().unwrap();
    let mut cache = ProgrammeCache::default();
    let previous = cache.measure(&paths, || Ok(())).unwrap();
    std::fs::copy(&replacement.0, &original.0).unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&original.0)
        .unwrap()
        .set_times(std::fs::FileTimes::new().set_modified(modified))
        .unwrap();
    assert_eq!(
        std::fs::metadata(&original.0).unwrap().modified().unwrap(),
        modified
    );
    assert!(previous.check_current(|| Ok(())).is_err());
    let fresh = cache.measure(&paths, || Ok(())).unwrap();
    assert!(!Arc::ptr_eq(&previous, &fresh));
    assert!(
        fresh.measurement().unwrap().integrated_lufs
            > previous.measurement().unwrap().integrated_lufs + 10.
    );
}
#[test]
fn complete_programme_uses_gated_energy_instead_of_track_lufs_averages() {
    let loud = wave(48000, 0.5, 2.);
    let quiet = wave(44100, 0.05, 2.);
    let mut cache = ProgrammeCache::default();
    let first = cache
        .measure(std::slice::from_ref(&loud.0), || Ok(()))
        .unwrap()
        .measurement()
        .unwrap();
    let second = cache
        .measure(std::slice::from_ref(&quiet.0), || Ok(()))
        .unwrap()
        .measurement()
        .unwrap();
    let paths = [loud.0.clone(), quiet.0.clone()];
    let album = cache
        .measure(&paths, || Ok(()))
        .unwrap()
        .measurement()
        .unwrap();
    assert!(album.integrated_lufs <= first.integrated_lufs + 0.2);
    assert!(album.integrated_lufs > second.integrated_lufs);
    assert!(
        (album.integrated_lufs - (first.integrated_lufs + second.integrated_lufs) / 2.).abs() > 2.
    );
    assert!(album.true_peak.unwrap() >= first.true_peak.unwrap() * 0.99);
    let profile = PlaybackProfile {
        normalize: Normalization::Album,
        ..PlaybackProfile::neutral()
    };
    let (a, _) = cache
        .source_gain(&profile, &loud.0, &paths, || Ok(()))
        .unwrap();
    let (b, _) = cache
        .source_gain(&profile, &quiet.0, &paths, || Ok(()))
        .unwrap();
    assert_eq!(a, b);
    assert!(matches!(a, SourceGain::Unprocessed { peak: Some(_), .. }));
}
#[test]
fn short_members_share_one_gate_and_cached_proof_is_reused_until_any_member_changes() {
    let first = wave(48000, 0.2, 0.25);
    let second = wave(48000, 0.2, 0.25);
    let paths = [first.0.clone(), second.0.clone()];
    let mut cache = ProgrammeCache::default();
    assert!(
        cache
            .measure(std::slice::from_ref(&first.0), || Ok(()))
            .unwrap()
            .measurement()
            .is_none()
    );
    let album = cache.measure(&paths, || Ok(())).unwrap();
    assert!(album.measurement().is_some());
    assert!(Arc::ptr_eq(
        &album,
        &cache.measure(&paths, || Ok(())).unwrap()
    ));
    let replacement = wave(48000, 0.4, 1.);
    std::fs::copy(&replacement.0, &second.0).unwrap();
    assert!(album.check_current(|| Ok(())).is_err());
    let fresh = cache.measure(&paths, || Ok(())).unwrap();
    assert!(!Arc::ptr_eq(&album, &fresh));
    assert_ne!(fresh.measurement(), album.measurement());
}
#[test]
fn cancellation_and_late_decode_failure_never_publish_a_partial_programme() {
    let valid = wave(48000, 0.2, 1.);
    let bad = Wave::new_f64(&[0.; 8], 1);
    std::fs::write(&bad.0, b"broken source").unwrap();
    let mut cache = ProgrammeCache::default();
    let previous = cache
        .measure(std::slice::from_ref(&valid.0), || Ok(()))
        .unwrap();
    assert!(
        cache
            .measure(&[valid.0.clone(), bad.0.clone()], || Ok(()))
            .is_err()
    );
    assert!(Arc::ptr_eq(
        &previous,
        &cache
            .measure(std::slice::from_ref(&valid.0), || Ok(()))
            .unwrap()
    ));
    let checks = Cell::new(0);
    let other = wave(48000, 0.3, 2.);
    let result = cache.measure(std::slice::from_ref(&other.0), || {
        checks.set(checks.get() + 1);
        if checks.get() > 5 {
            Err("retired".into())
        } else {
            Ok(())
        }
    });
    assert_eq!(result.unwrap_err(), "retired");
    assert!(Arc::ptr_eq(
        &previous,
        &cache
            .measure(std::slice::from_ref(&valid.0), || Ok(()))
            .unwrap()
    ));
    assert!(cache.measure(&[] as &[PathBuf], || Ok(())).is_err());
    let profile = PlaybackProfile {
        normalize: Normalization::Album,
        ..PlaybackProfile::neutral()
    };
    assert!(
        cache
            .source_gain(
                &profile,
                &other.0,
                std::slice::from_ref(&valid.0),
                || Ok(())
            )
            .is_err()
    );
}
#[test]
fn silent_album_has_no_invented_normalization_gain() {
    let silent = wave(48000, 0., 1.);
    let mut cache = ProgrammeCache::default();
    let profile = PlaybackProfile {
        normalize: Normalization::Album,
        ..PlaybackProfile::neutral()
    };
    assert!(
        cache
            .measure(std::slice::from_ref(&silent.0), || Ok(()))
            .unwrap()
            .measurement()
            .is_none()
    );
    assert!(
        cache
            .source_gain(&profile, &silent.0, std::slice::from_ref(&silent.0), || Ok(
                ()
            ))
            .is_err()
    );
}

struct PrimedReader {
    samples: Vec<f64>,
    stage: usize,
}
impl ProgrammeReader for PrimedReader {
    fn format(&self) -> crate::dsp::PcmFormat {
        crate::dsp::PcmFormat::new(48000, 1).unwrap()
    }
    fn next_pcm(
        &mut self,
        current: &dyn Fn() -> Result<(), String>,
    ) -> Result<Option<&[f64]>, String> {
        current()?;
        self.stage += 1;
        Ok(match self.stage {
            1 => Some(&[]),
            2 => Some(&self.samples),
            _ => None,
        })
    }
}
#[test]
fn decoder_priming_without_pcm_does_not_truncate_or_poison_album_loudness() {
    let samples = (0..48000)
        .map(|n| 0.2 * (std::f64::consts::TAU * 1000. * n as f64 / 48000.).sin())
        .collect();
    let mut samples = Some(samples);
    let measurement = measure_readers(
        &[()],
        |_| {
            Ok(Some(PrimedReader {
                samples: samples.take().unwrap(),
                stage: 0,
            }))
        },
        || Ok(()),
    )
    .unwrap();
    assert!(measurement.is_some());
}

#[test]
fn cancellation_during_unsupported_source_open_remains_a_cancellation() {
    let active = Cell::new(true);
    let result = measure_readers::<_, PrimedReader>(
        &[()],
        |_| {
            active.set(false);
            Ok(None)
        },
        || {
            if active.get() {
                Ok(())
            } else {
                Err("retired".into())
            }
        },
    );
    assert_eq!(result.unwrap_err(), "retired");
}
