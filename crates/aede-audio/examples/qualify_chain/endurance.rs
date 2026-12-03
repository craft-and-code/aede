//! Repeated source/session lifecycles in one process, without opening a device or network output.
use super::*;

pub(super) fn run(seconds: u64) -> Result<Value, String> {
    if !(1..=86400).contains(&seconds) {
        return Err("endurance requires 1–86400 seconds".into());
    }
    let begin = Instant::now();
    let mut baselines = vec![Value::Null; 64];
    let mut cases = 0usize;
    let mut over_audio_duration = 0u64;
    let mut maximum_ratio = 0f64;
    let mut maximum_block_ms = 0f64;
    let mut slowest_case = Value::Null;
    let mut maximum_outstanding = 0u64;
    let mut case_totals = [0u64; 64];
    while begin.elapsed() < Duration::from_secs(seconds) {
        let index = cases % 64;
        let rate = [44100, 48000, 88200, 96000, 176400, 192000, 352800, 384000][index / 8];
        let mask = [1, 3, 0x3f, 0x63f][index / 2 % 4];
        let mut profile = PlaybackProfile::neutral();
        if index % 2 == 1 {
            profile.effects.ceiling_db = Some(-1.);
        }
        let scope = Scope::enter().map_err(str::to_owned)?;
        let started = Instant::now();
        let row = diagnostic_bench::run_synthetic(
            PcmFormat::with_layout(
                rate,
                ChannelLayout::from_mask(mask).map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?,
            &settings(profile),
            || {
                if started.elapsed() > Duration::from_secs(60) {
                    Err("endurance case timed out".into())
                } else {
                    Ok(())
                }
            },
        )?;
        let allocated = scope.finish();
        maximum_outstanding = maximum_outstanding.max(allocated.peak_outstanding_bytes);
        check(&row, &mut baselines[index], rate, mask)?;
        let number = |name: &str| {
            row[name]
                .as_f64()
                .ok_or_else(|| format!("missing endurance metric: {name}"))
        };
        let ratio = (number("decodeMs")?
            + number("dspMs")?
            + number("queueConversionMs")?
            + number("finishMs")?)
            / number("audioMs")?;
        over_audio_duration += u64::from(ratio >= 1.);
        if ratio > maximum_ratio {
            maximum_ratio = ratio;
            slowest_case = json!({"index":index,"input":row["input"],"output":row["output"],"truePeak":index % 2 == 1,"processingAudioRatio":ratio});
        }
        maximum_block_ms = maximum_block_ms.max(number("maximumBlockMs")?);
        case_totals[index] += 1;
        cases += 1;
    }
    Ok(
        json!({"version":1,"scope":"single_process_repeated_decode_dsp_queue_lifecycles",
        "elapsedMs":begin.elapsed().as_secs_f64()*1000.,"cases":cases,"casesAtOrAboveAudioDuration":over_audio_duration,"caseCounts":case_totals.to_vec(),
        "coveredCases":baselines.iter().filter(|v| !v.is_null()).count(),"matrixCases":64,
        "stableFormatsFramesAndPcm":true,"fingerprintScope":"final_device_words","maximumProcessingAudioRatio":maximum_ratio,
        "maximumBlockMs":maximum_block_ms,"slowestCase":slowest_case,"maximumScopedOutstandingBytes":maximum_outstanding,
        "hardwareDeadlineQualified":false,"physicalOutputMeasured":false,"bitPerfectDopExercised":false}),
    )
}
fn check(row: &Value, baseline: &mut Value, rate: u32, mask: u32) -> Result<(), String> {
    if row["input"]["rate"] != rate
        || row["input"]["mask"] != mask
        || row["input"]["channels"] != mask.count_ones()
        || row["inputFrames"] != rate
        || row["outputFrames"] != rate
        || row["diagnostics"]["input_frames"] != rate
        || row["diagnostics"]["output_frames"] != rate
        || row["complete"] != true
        || row["input"]["rate"] != row["output"]["rate"]
        || row["input"]["mask"] != row["output"]["mask"]
        || row["input"]["channels"] != row["output"]["channels"]
        || row["output"]["sampleFormat"] != "f64"
        || row["fingerprintScope"] != "final_device_words"
        || row["pcmFingerprint"].as_str().is_none_or(|v| v.len() != 16)
        || row["diagnostics"]["guarded_samples"] != 0
    {
        return Err("endurance changed format or produced incomplete/invalid PCM".into());
    }
    let identity = json!({"input":row["input"],"output":row["output"],"inputFrames":row["inputFrames"],
        "outputFrames":row["outputFrames"],"pcmFingerprint":row["pcmFingerprint"]});
    if baseline.is_null() {
        *baseline = identity;
    } else if *baseline != identity {
        return Err("endurance PCM or frame count changed between repeated cases".into());
    }
    Ok(())
}
#[cfg(test)]
#[path = "endurance_tests.rs"]
mod tests;
