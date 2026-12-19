use super::*;
use serde_json::Value;
#[test]
fn album_documents_extract_only_eq_gain_and_leave_the_output_profile_unchanged() {
    let mut source = PlaybackProfile::neutral();
    source.preamp = -3.;
    source.effects.crossfeed = 0.4;
    source.effects.ceiling_db = Some(-1.);
    source.effects.equalizer.enabled = true;
    source.effects.equalizer.bands[0].enabled = true;
    source.effects.equalizer.bands[0].gain_db = 3.;
    let original = source.clone();
    let album = AlbumProfile::from_profile(&source).unwrap();
    assert_eq!(AlbumProfile::parse(&album.document()).unwrap(), album);
    assert_eq!(album.preamp_db(), -3.);
    assert_eq!(source, original);
    let editor = album.profile();
    assert_eq!(editor.effects.crossfeed, 0.);
    assert!(editor.effects.ceiling_db.is_none());
    assert_eq!(editor.effects.equalizer, source.effects.equalizer);
    for layout in [
        ChannelLayout::MONO,
        ChannelLayout::STEREO,
        ChannelLayout::from_mask(0x63f).unwrap(),
    ] {
        let pre = album.source_profile(layout).unwrap().unwrap();
        assert_eq!(pre.channels.len(), layout.channels() as usize);
        assert!(
            pre.channels
                .iter()
                .all(|c| c.gain_db == 0. && c.impulse.is_none())
        );
    }
}
#[test]
fn centre_mono_album_eq_follows_the_mapped_speaker_on_native_and_stereo_routes() {
    let centre = ChannelLayout::Mask(0x4);
    let wide = ChannelLayout::Mask(0x63f);
    let mut correction = PlaybackProfile::neutral();
    correction.effects.equalizer.enabled = true;
    correction.effects.equalizer.bands[0].enabled = true;
    correction.effects.equalizer.bands[0].gain_db = 6.;
    let album = AlbumProfile::from_profile(&correction).unwrap();
    let input: Vec<_> = (0..256)
        .map(|n| 0.125 * (f64::from(n) * 0.035).sin())
        .collect();
    let mut mono = multichannel::Processor::new(
        48_000,
        centre,
        album.source_profile(centre).unwrap().unwrap(),
    )
    .unwrap();
    let expected = mono.push(&input).unwrap();
    assert_ne!(expected, input.as_slice());

    let native = album.for_bus(centre, wide).unwrap().unwrap();
    for (slot, channel) in native.channels.iter().enumerate() {
        assert_eq!(channel.equalizer.active(), slot == 2);
    }
    for layout in [wide, ChannelLayout::STEREO] {
        let mapper = super::super::SpeakerMapper::new(centre, layout).unwrap();
        let mapped = |sample| mapper.frame([sample, 0., 0., 0., 0., 0., 0., 0.]).unwrap();
        let bus: Vec<_> = input.iter().copied().flat_map(&mapped).collect();
        let expected: Vec<_> = expected.iter().copied().flat_map(mapped).collect();
        let mut processor = multichannel::Processor::new(
            48_000,
            wide,
            album.fixed_bus(centre, 8).unwrap().unwrap(),
        )
        .unwrap();
        assert_eq!(processor.push(&bus).unwrap(), expected.as_slice());
    }
}

#[test]
fn album_documents_refuse_output_resources_unknown_fields_and_bad_values() {
    let album = AlbumProfile::from_profile(&PlaybackProfile::neutral()).unwrap();
    for (key, value) in [
        ("preamp", json!(13)),
        ("version", json!(2)),
        ("impulse", json!(null)),
        ("equalizer", json!(null)),
    ] {
        let mut document: Value = serde_json::from_str(&album.document()).unwrap();
        document[key] = value;
        assert!(
            AlbumProfile::parse(&document.to_string()).is_err(),
            "{document}"
        );
    }
}

#[test]
fn album_gain_is_resolved_once_and_continuous_mixer_filters_survive_track_boundaries() {
    let mut base = PlaybackProfile::neutral();
    base.normalize = super::super::Normalization::Off;
    let mut correction = PlaybackProfile::neutral();
    correction.preamp = -3.;
    correction.effects.equalizer.enabled = true;
    correction.effects.equalizer.bands[0].enabled = true;
    correction.effects.equalizer.bands[0].gain_db = 4.;
    let album = AlbumProfile::from_profile(&correction).unwrap();
    let controls = base
        .prepare_album(
            48000,
            super::super::SourceGain::AlreadyApplied { peak: Some(0.2) },
            Some(&album),
        )
        .unwrap();
    assert!((controls.gain_db + 3.).abs() < 0.0001);
    assert_eq!(base.preamp, 0.);
    let input: Vec<[f64; 8]> = (0..4096)
        .map(|i| {
            let sample = (i as f64 * 0.04).sin() * 0.1;
            [sample, sample, 0., 0., 0., 0., 0., 0.]
        })
        .collect();
    let render = |split: bool| {
        let mut source = super::super::ChannelSourceProcessor::<8>::new(48000);
        let mut output = Vec::new();
        let parts = if split {
            vec![&input[..641], &input[641..]]
        } else {
            vec![&input[..]]
        };
        for (token, samples) in parts.into_iter().enumerate() {
            for part in source
                .begin_output_filtered(
                    token,
                    48000,
                    controls.tone,
                    controls.gain_db,
                    true,
                    album.fixed_bus(ChannelLayout::STEREO, 8).unwrap(),
                )
                .unwrap()
            {
                output.extend(part.frames);
            }
            for part in source.push(samples).unwrap() {
                output.extend(part.frames);
            }
            for part in source.end().unwrap() {
                output.extend(part.frames);
            }
        }
        for part in source.finish().unwrap() {
            output.extend(part.frames);
        }
        output
    };
    let output = render(false);
    assert_eq!(output, render(true));
    assert_eq!(output.len(), input.len());
    assert!(
        output
            .iter()
            .all(|frame| frame[2..].iter().all(|sample| *sample == 0.))
    );
}
