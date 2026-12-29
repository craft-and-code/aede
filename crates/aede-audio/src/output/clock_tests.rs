use super::open_pcm_clock;
use std::cell::Cell;

fn pcm_config(rate: u32) -> cpal::SupportedStreamConfig {
    cpal::SupportedStreamConfig::new(
        2,
        rate,
        cpal::SupportedBufferSize::Unknown,
        cpal::SampleFormat::F32,
    )
}

#[test]
fn automatic_pcm_opens_the_source_rate_when_supported() {
    let output = open_pcm_clock(
        44_100,
        None,
        |requested, required| {
            assert!(!required);
            Ok(pcm_config(requested.unwrap_or(48_000)))
        },
        || Ok(()),
        |config| Ok(config.sample_rate()),
    )
    .unwrap();
    assert_eq!(output, 44_100);
}

#[test]
fn automatic_pcm_opens_the_device_rate_when_the_source_rate_is_unavailable() {
    let output = open_pcm_clock(
        44_100,
        None,
        |requested, required| {
            assert!(!required);
            assert_eq!(requested, Some(44_100));
            Ok(pcm_config(48_000))
        },
        || Ok(()),
        |config| Ok(config.sample_rate()),
    )
    .unwrap();
    assert_eq!(output, 48_000);
}

#[test]
fn automatic_pcm_retries_the_device_rate_if_opening_the_advertised_rate_fails() {
    let mut opened = Vec::new();
    let output = open_pcm_clock(
        44_100,
        None,
        |requested, _| Ok(pcm_config(requested.unwrap_or(48_000))),
        || Ok(()),
        |config| {
            let rate = config.sample_rate();
            opened.push(rate);
            if rate == 44_100 {
                Err("Unsupported output format.".into())
            } else {
                Ok(rate)
            }
        },
    )
    .unwrap();
    assert_eq!(output, 48_000);
    assert_eq!(opened, [44_100, 48_000]);
}

#[test]
fn automatic_pcm_retries_a_different_device_format_at_the_same_clock() {
    let mut opened = Vec::new();
    let output = open_pcm_clock(
        48_000,
        None,
        |requested, _| {
            Ok(if requested.is_some() {
                pcm_config(48_000)
            } else {
                cpal::SupportedStreamConfig::new(
                    2,
                    48_000,
                    cpal::SupportedBufferSize::Unknown,
                    cpal::SampleFormat::I16,
                )
            })
        },
        || Ok(()),
        |config| {
            opened.push(config.sample_format());
            match config.sample_format() {
                cpal::SampleFormat::I16 => Ok(config.sample_rate()),
                _ => Err("The device did not start in this sample format.".into()),
            }
        },
    );
    assert_eq!(output, Ok(48_000));
    assert_eq!(opened, [cpal::SampleFormat::F32, cpal::SampleFormat::I16]);
}

#[test]
fn replacing_playback_during_clock_negotiation_returns_the_admission_error() {
    for retire_after in [1, 2] {
        let attempts = Cell::new(0);
        let error = open_pcm_clock(
            44_100,
            None,
            |requested, _| Ok(pcm_config(requested.unwrap_or(48_000))),
            || {
                if attempts.get() >= retire_after {
                    Err("Playback request was superseded.".into())
                } else {
                    Ok(())
                }
            },
            |config| {
                attempts.set(attempts.get() + 1);
                Err::<u32, _>(format!("The device rejected {} Hz.", config.sample_rate()))
            },
        )
        .unwrap_err();
        assert_eq!(error, "Playback request was superseded.");
        assert_eq!(attempts.get(), retire_after);
    }
}

#[test]
fn a_profile_clock_overrides_the_source_and_does_not_fall_back() {
    for fail in [false, true] {
        let output = open_pcm_clock(
            44_100,
            Some(96_000),
            |requested, required| {
                assert!(required);
                assert_eq!(requested, Some(96_000));
                Ok(pcm_config(96_000))
            },
            || Ok(()),
            |config| {
                assert_eq!(config.sample_rate(), 96_000);
                if fail {
                    Err("Unsupported output format.".into())
                } else {
                    Ok(config.sample_rate())
                }
            },
        );
        if fail {
            assert_eq!(output.unwrap_err(), "Unsupported output format.");
        } else {
            assert_eq!(output.unwrap(), 96_000);
        }
    }
}

#[test]
fn cancellation_during_device_discovery_prevents_any_open_or_retry() {
    let retired = Cell::new(false);
    let result = open_pcm_clock(
        44_100,
        None,
        |_, _| {
            assert!(!retired.replace(true));
            Err("Driver error".into())
        },
        || {
            if retired.get() {
                Err("Stopped".into())
            } else {
                Ok(())
            }
        },
        |_| panic!("unexpected device open"),
    );
    assert_eq!(result, Err::<(), _>("Stopped".into()));
}

#[test]
fn an_unavailable_clock_query_can_still_use_the_default_device() {
    let output = open_pcm_clock(
        44_100,
        None,
        |requested, _| match requested {
            Some(_) => Err("Unsupported clock".into()),
            None => Ok(pcm_config(48_000)),
        },
        || Ok(()),
        |config| Ok(config.sample_rate()),
    );
    assert_eq!(output, Ok(48_000));
}
