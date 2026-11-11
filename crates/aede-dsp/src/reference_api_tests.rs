//! Independent FFmpeg filter API oracle, not a second copy of our coefficient formulas.
use crate::{
    Dsp, PcmFormat, ToneControls,
    equalizer::{Band, EqualizerProfile, FilterKind, ParametricEqualizer},
};
use std::{
    fs,
    path::PathBuf,
    process::{Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

struct Workspace(PathBuf);
impl Workspace {
    fn new() -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("aede-dsp-reference-{}-{stamp}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn compare(&self, rate: u32, filter: &str, expected: &[f32]) -> f64 {
        let result = Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-nostdin",
                "-y",
                "-f",
                "f32le",
                "-ar",
                &rate.to_string(),
                "-ac",
                "2",
                "-i",
            ])
            .arg(self.0.join("input.f32"))
            .args(["-af", filter, "-f", "f32le"])
            .arg(self.0.join("output.f32"))
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{filter}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        let bytes = fs::read(self.0.join("output.f32")).unwrap();
        assert_eq!(bytes.len(), expected.len() * 4);
        let difference = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .zip(expected)
            .map(|(sample, expected)| {
                (f64::from(f32::from_le_bytes(*sample)) - f64::from(*expected)).abs()
            })
            .fold(0., f64::max);
        assert!(
            difference < 1e-6,
            "rate={rate}, {filter}: sample error={difference}"
        );
        difference
    }
}
impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn rendered_shelves_and_parametric_shapes_match_the_independent_ffmpeg_api() {
    match Command::new("ffmpeg")
        .arg("-version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
    {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            assert_ne!(
                std::env::var("AEDE_REQUIRE_FFMPEG").as_deref(),
                Ok("1"),
                "FFmpeg is required for reference filter checks"
            );
            eprintln!("FFmpeg unavailable: independent filter API check skipped");
            return;
        }
        result => assert!(result.unwrap().success(), "FFmpeg reference is unavailable"),
    }
    let work = Workspace::new();
    let mut cases = 0;
    let mut maximum = 0_f64;
    for rate in [8000, 44100, 48000, 96000, 192000] {
        // Different tones/phase in each channel expose shared-state/channel-order mistakes.
        let input: Vec<f32> = (0..4096)
            .flat_map(|n| {
                let t = f64::from(n) / f64::from(rate);
                let tau = std::f64::consts::TAU;
                [
                    ((tau * 37. * t).sin() * 0.02 + (tau * 997. * t).sin() * 0.01) as f32,
                    ((tau * 83. * t).cos() * 0.017
                        + (tau * f64::from(rate) * 0.27 * t).sin() * 0.01)
                        as f32,
                ]
            })
            .collect();
        fs::write(
            work.0.join("input.f32"),
            input
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect::<Vec<_>>(),
        )
        .unwrap();
        for (bass, treble) in [(6., 0.), (-12., 0.), (0., 6.), (0., -12.), (12., -6.)] {
            let mut dsp = Dsp::new(PcmFormat::new(rate, 2).unwrap());
            dsp.set_tone(ToneControls::new(bass, treble).unwrap())
                .unwrap();
            let mut actual = input.clone();
            dsp.process(&mut actual).unwrap();
            let low = 120_f64.min(f64::from(rate) * 0.35);
            let high = 4000_f64.min(f64::from(rate) * 0.35);
            let q = std::f64::consts::FRAC_1_SQRT_2;
            // FFmpeg's bass/treble use a different shelf beta convention. These explicit
            // low/high-shelf APIs implement the same W3C/RBJ Q definition as our filters.
            let filter = format!(
                "lowshelf=g={bass}:f={low}:t=q:w={q}:r=f64,highshelf=g={treble}:f={high}:t=q:w={q}:r=f64"
            );
            maximum = maximum.max(work.compare(rate, &filter, &actual));
            cases += 1;
        }
        for (kind, name, gain) in [
            (FilterKind::Bell, "equalizer", 6.),
            (FilterKind::LowShelf, "lowshelf", -6.),
            (FilterKind::HighShelf, "highshelf", 12.),
            (FilterKind::LowPass, "lowpass", 0.),
            (FilterKind::HighPass, "highpass", 0.),
            (FilterKind::Notch, "bandreject", 0.),
        ] {
            for q in [0.1, std::f32::consts::FRAC_1_SQRT_2, 20.] {
                let profile = EqualizerProfile {
                    enabled: true,
                    band_count: 1,
                    bands: vec![Band {
                        enabled: true,
                        kind,
                        frequency_hz: 1000.,
                        gain_db: gain,
                        q,
                    }],
                    ..Default::default()
                };
                let mut eq = ParametricEqualizer::new(rate, 2, &profile).unwrap();
                let mut actual = input.clone();
                eq.process_interleaved(&mut actual).unwrap();
                // Convert the retained f32 Q without losing digits in the reference request.
                let q = f64::from(q);
                let gain_option = if kind.has_gain() {
                    format!(":g={gain}")
                } else {
                    String::new()
                };
                let filter = format!("{name}=f=1000:t=q:w={q}{gain_option}:r=f64");
                maximum = maximum.max(work.compare(rate, &filter, &actual));
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 115);
    eprintln!("FFmpeg filter API: {cases} cases, maximum sample error {maximum:e}");
}
