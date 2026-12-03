//! Silent software qualification. No sound device, network, catalogue or user-store access.
use aede_audio::{
    diagnostic_bench::{self, Settings},
    dsp::{ChannelLayout, PcmFormat, QuantizationMode, loudness::LoudnessProgramme},
    playback::PlaybackProfile,
    realtime_audit::{Allocator, Scope},
};
use serde_json::{Value, json};
use std::{
    path::Path,
    time::{Duration, Instant},
};
#[path = "qualify_chain/endurance.rs"]
mod endurance;
#[global_allocator]
static ALLOCATOR: Allocator = Allocator;
fn settings(profile: PlaybackProfile) -> Settings {
    let rate = profile.render.output_rate;
    Settings {
        profile,
        volume: 1.,
        rate,
        layout: None,
        sample_format: cpal::SampleFormat::F64,
        quantization: QuantizationMode::PreserveExact,
        maximum_frames: 384_000 * 30,
    }
}
fn meter(path: &Path) -> Result<Value, String> {
    let mut decoder =
        aede_audio::decode::PcmStreamDecoder::open_for_playback(path).map_err(|e| e.to_string())?;
    let format = PcmFormat::with_layout(
        decoder.sample_rate,
        ChannelLayout::from_mask(decoder.channel_mask.ok_or("unknown source speakers")?)
            .map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let mut programme = LoudnessProgramme::new();
    let mut frames = 0u64;
    while let Some(pcm) = decoder.next_chunk_f64().map_err(|e| e.to_string())? {
        frames += (pcm.len() / decoder.channels) as u64;
        if frames > u64::from(format.sample_rate()) * 600 {
            return Err("meter fixture exceeds ten minutes".into());
        }
        programme.push(format, &pcm).map_err(|e| e.to_string())?;
    }
    let measured = programme
        .measurement()
        .map_err(|e| e.to_string())?
        .ok_or("no complete audible programme")?;
    Ok(
        json!({"scope":"source_programme_meter","complete":true,"frames":frames,"rate":format.sample_rate(),"channels":format.channels(),"mask":format.layout().mask(),"integratedLufs":measured.integrated_lufs,"truePeakDbtp":measured.true_peak.map(|p|20.*p.log10())}),
    )
}
fn execute() -> Result<Value, String> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if let [mode, file] = args.as_slice()
        && mode == "--meter"
    {
        return meter(Path::new(file));
    }
    if let [mode, seconds] = args.as_slice()
        && mode == "--endurance"
    {
        return endurance::run(seconds.parse().map_err(|_| "invalid endurance duration")?);
    }
    let begin = Instant::now();
    let valid = || {
        if begin.elapsed() > Duration::from_secs(60) {
            Err("software experiment exceeded 60 seconds".into())
        } else {
            Ok(())
        }
    };
    let scope = Scope::enter().map_err(str::to_owned)?;
    let results = match args.as_slice() {
        [mode] if mode == "--matrix" => {
            let mut rows = Vec::new();
            for rate in [44100, 48000, 88200, 96000, 176400, 192000, 352800, 384000] {
                for mask in [1, 3, 0x3f, 0x63f] {
                    let format = PcmFormat::with_layout(
                        rate,
                        ChannelLayout::from_mask(mask).map_err(|e| e.to_string())?,
                    )
                    .map_err(|e| e.to_string())?;
                    for protect in [false, true] {
                        let mut profile = PlaybackProfile::neutral();
                        if protect {
                            profile.effects.ceiling_db = Some(-1.);
                        }
                        let mut result =
                            diagnostic_bench::run_synthetic(format, &settings(profile), valid)?;
                        result["profile"] = json!(if protect { "true_peak" } else { "neutral" });
                        rows.push(result);
                    }
                }
            }
            json!(rows)
        }
        [mode, file] if mode == "--input" => diagnostic_bench::run(
            Path::new(file),
            &settings(PlaybackProfile::neutral()),
            valid,
        )?,
        [mode, file, option, profile] if mode == "--input" && option == "--profile" => {
            let bytes = std::fs::read(profile).map_err(|e| e.to_string())?;
            let profile = PlaybackProfile::from_json(
                std::str::from_utf8(&bytes).map_err(|e| e.to_string())?,
            )?;
            diagnostic_bench::run(Path::new(file), &settings(profile), valid)?
        }
        _ => {
            return Err(
                "usage: qualify_chain --matrix | --input FILE [--profile JSON] | --meter FILE | --endurance SECONDS"
                    .into(),
            );
        }
    };
    let allocation = scope.finish();
    Ok(
        json!({"version":1,"results":results,"allocationScope":"current_thread_experiment_including_fixture_and_report","allocations":allocation.allocations,"allocatedBytes":allocation.allocated_bytes,"peakOutstandingBytes":allocation.peak_outstanding_bytes}),
    )
}
fn main() {
    match execute() {
        Ok(report) => println!("{report}"),
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    }
}
