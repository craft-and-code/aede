//! Differential oracle for the tuple-buffer/indexed-attack implementation in eb619318.
//! Keep its arithmetic and indexing independent from the optimized gain ring.
use super::*;

fn legacy<const N: usize>(
    rate: u32,
    ceiling_db: f64,
    samples: &[[f64; N]],
) -> Result<(Vec<[f64; N]>, LimiterStats), Error> {
    let lookahead = (rate as usize / 200).max(1);
    let latency = lookahead + HISTORY;
    let ceiling = 10_f64.powf(ceiling_db / 20.);
    let working = 10_f64.powf((ceiling_db - RESERVE_DB) / 20.);
    let release = (-1. / (0.1 * f64::from(rate))).exp();
    let mut detector = LinkedTruePeak::<N>::new();
    let mut verification = LinkedTruePeak::<N>::new();
    let mut delay = VecDeque::new();
    let mut gain = 1.;
    let mut previous_target = 1.;
    let mut stats = LimiterStats::default();
    let mut output = Vec::new();
    for frame in samples
        .iter()
        .copied()
        .chain(std::iter::repeat_n([0.; N], latency))
    {
        let peak = detector.push(frame)?;
        let target = if peak > working { working / peak } else { 1. };
        gain = (1. - (1. - gain) * release).min(target);
        delay.push_back((frame, gain));
        if target < 1. {
            let length = delay.len();
            for age in 0..HISTORY.min(length) {
                let at = length - 1 - age;
                delay[at].1 = delay[at].1.min(target);
            }
            if target < previous_target {
                for age in HISTORY..(HISTORY + lookahead).min(length) {
                    let phase = (age - HISTORY) as f64 / lookahead as f64;
                    let attack = target + (1. - target) * phase;
                    let at = length - 1 - age;
                    delay[at].1 = delay[at].1.min(attack);
                }
            }
        }
        previous_target = target;
        if delay.len() > latency {
            let (frame, gain) = delay.pop_front().unwrap();
            let processed = frame.map(|v| v * gain);
            verification.push(processed)?;
            if verification.peak() > ceiling * (1. + 1e-6) {
                return Err(Error::CeilingExceeded);
            }
            let reduction = if gain > 0. {
                -20. * gain.log10()
            } else {
                f64::INFINITY
            };
            stats.reduction_db = reduction;
            stats.maximum_reduction_db = stats.maximum_reduction_db.max(reduction);
            output.push(processed);
        }
    }
    verification.finish()?;
    if verification.peak() > ceiling * (1. + 1e-6) {
        return Err(Error::CeilingExceeded);
    }
    stats.input_peak_dbtp = detector.dbtp();
    stats.output_peak_dbtp = verification.dbtp();
    Ok((output, stats))
}

fn observed<const N: usize>(
    rate: u32,
    ceiling: f64,
    samples: &[[f64; N]],
    block: usize,
) -> Result<(Vec<[f64; N]>, LimiterStats), Error> {
    let mut limiter = LinkedLimiter::<N>::new(rate, ceiling)?;
    let mut output = Vec::new();
    for chunk in samples.chunks(block) {
        assert!(limiter.push(&[]).unwrap().is_empty());
        for invalid in [f64::NAN, f64::INFINITY, -1e13] {
            let mut frame = [0.; N];
            frame[N - 1] = invalid;
            assert_eq!(
                limiter.push(&[[0.125; N], frame]).err(),
                Some(Error::InvalidPcm)
            );
        }
        output.extend_from_slice(limiter.push(chunk)?);
    }
    output.extend_from_slice(limiter.finish()?);
    let stats = limiter.stats();
    assert!(limiter.finish()?.is_empty());
    assert_eq!(limiter.push(&[]).err(), Some(Error::Finished));
    Ok((output, stats))
}

fn stats_words(stats: LimiterStats) -> [u64; 4] {
    [
        stats.reduction_db,
        stats.maximum_reduction_db,
        stats.input_peak_dbtp,
        stats.output_peak_dbtp,
    ]
    .map(f64::to_bits)
}

fn compare<const N: usize>() {
    for rate in [8000, 44100, 88201, 384000] {
        let latency = rate as usize / 200 + HISTORY;
        for frames in [
            0,
            1,
            63,
            64,
            65,
            latency - 1,
            latency,
            latency + 1,
            3 * latency + 17,
        ] {
            let source: Vec<[f64; N]> = (0..frames)
                .map(|n| {
                    std::array::from_fn(|ch| {
                        if n % 173 < 31 {
                            1.4 * (n as f64 * (0.17 + ch as f64 * 0.07)).sin()
                        } else {
                            0.01 + ((n * N + ch) % 29) as f64 * 2_f64.powi(-50)
                        }
                    })
                })
                .collect();
            for ceiling in [-24., -1., -0.1] {
                let (expected, stats) = legacy(rate, ceiling, &source).unwrap();
                assert_eq!(expected.len(), frames);
                for block in [1, 113] {
                    let (actual, actual_stats) = observed(rate, ceiling, &source, block).unwrap();
                    assert_eq!(actual.len(), expected.len());
                    for (a, b) in actual.iter().flatten().zip(expected.iter().flatten()) {
                        assert_eq!(
                            a.to_bits(),
                            b.to_bits(),
                            "{rate}/{N}/{frames}/{ceiling}/{block}"
                        );
                    }
                    assert_eq!(stats_words(actual_stats), stats_words(stats));
                }
            }
        }
    }
}

#[test]
fn optimized_limiter_matches_legacy_words_stats_and_lifecycle_across_ring_wraps() {
    compare::<1>();
    compare::<2>();
    compare::<3>();
    compare::<4>();
    compare::<5>();
    compare::<6>();
    compare::<7>();
    compare::<8>();
}
