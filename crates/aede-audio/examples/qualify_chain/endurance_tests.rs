use super::*;
#[test]
fn endurance_refuses_changed_words_frames_layouts_or_guarded_samples() {
    let row = json!({"input":{"rate":384000,"channels":8,"mask":0x63f},"output":{"rate":384000,"channels":8,"mask":0x63f,"sampleFormat":"f64"},"inputFrames":384000,"outputFrames":384000,"complete":true,"pcmFingerprint":"0123456789abcdef","fingerprintScope":"final_device_words","diagnostics":{"guarded_samples":0,"input_frames":384000,"output_frames":384000}});
    let mut baseline = Value::Null;
    check(&row, &mut baseline, 384000, 0x63f).unwrap();
    check(&row, &mut baseline, 384000, 0x63f).unwrap();
    for (field, value) in [
        ("pcmFingerprint", json!("1123456789abcdef")),
        ("outputFrames", json!(383999)),
        ("complete", json!(false)),
    ] {
        let mut changed = row.clone();
        changed[field] = value;
        assert!(check(&changed, &mut baseline, 384000, 0x63f).is_err());
    }
    assert!(check(&row, &mut Value::Null, 192000, 0x63f).is_err());
    assert!(check(&row, &mut Value::Null, 384000, 0x3f).is_err());
    let mut changed = row.clone();
    changed["output"]["mask"] = json!(3);
    assert!(check(&changed, &mut Value::Null, 384000, 0x63f).is_err());
    changed = row;
    changed["diagnostics"]["guarded_samples"] = json!(1);
    assert!(check(&changed, &mut Value::Null, 384000, 0x63f).is_err());
}

#[test]
fn first_endurance_cycle_cannot_establish_a_truncated_or_extended_baseline() {
    let row = json!({"input":{"rate":384000,"channels":8,"mask":0x63f},"output":{"rate":384000,"channels":8,"mask":0x63f,"sampleFormat":"f64"},"inputFrames":384000,"outputFrames":384000,"complete":true,"pcmFingerprint":"0123456789abcdef","fingerprintScope":"final_device_words","diagnostics":{"guarded_samples":0,"input_frames":384000,"output_frames":384000}});
    for frames in [json!(0), json!(383999), json!(384001), Value::Null] {
        let mut changed = row.clone();
        changed["outputFrames"] = frames;
        assert!(
            check(&changed, &mut Value::Null, 384000, 0x63f).is_err(),
            "invalid first output was accepted"
        );
    }
}

#[test]
fn explicit_qualification_profile_clock_is_used_by_the_real_pcm_pipeline() {
    for mask in [3, 0x3f] {
        let mut profile = PlaybackProfile::neutral();
        profile.render.output_rate = Some(96000);
        let format =
            PcmFormat::with_layout(48000, ChannelLayout::from_mask(mask).unwrap()).unwrap();
        let result =
            diagnostic_bench::run_synthetic(format, &settings(profile), || Ok(())).unwrap();
        assert_eq!(result["input"]["rate"], 48000);
        assert_eq!(
            result["output"]["rate"], 96000,
            "explicit profile clock was ignored"
        );
        assert_eq!(result["output"]["mask"], mask);
        assert_eq!(result["output"]["sampleFormat"], "f64");
        assert_eq!(result["inputFrames"], 48000);
        assert_eq!(result["outputFrames"], 96000);
    }
}
