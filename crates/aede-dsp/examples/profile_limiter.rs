//! Silent 384-kHz/7.1 throughput and bit-pattern comparison; no audio device is opened.
//! Run the same release executable before/after an optimization. Timings exclude
//! signal generation and output hashing. Hashes are regression probes, not fidelity certificates.
use aede_dsp::effects::{LinkedLimiter, LinkedTruePeak};
use std::{error::Error, hint::black_box, time::Instant};

fn signal(kind: &str, frames: usize) -> Vec<[f64; 8]> {
    (0..frames)
        .map(|n| {
            std::array::from_fn(|ch| {
                let phase = std::f64::consts::TAU * n as f64 / 384_000.;
                match kind {
                    "quiet" => 0.1 * (997. * phase + ch as f64).sin(),
                    "coherent" => 0.95 * (997. * phase).sin(),
                    "independent" => 1.4 * ((997. + 431. * ch as f64) * phase).sin(),
                    "rising" => 0.1 + 2.9 * n as f64 / (frames - 1) as f64,
                    "transient" => {
                        if n % 7_919 < 31 {
                            3. * ((0.31 + ch as f64 * 0.013) * n as f64).sin()
                        } else {
                            0.
                        }
                    }
                    _ => unreachable!("fixed profiling signal"),
                }
            })
        })
        .collect()
}
fn hash(mut state: u64, output: &[[f64; 8]]) -> u64 {
    for value in output.iter().flatten() {
        state = state.rotate_left(7) ^ value.to_bits();
        state = state.wrapping_mul(0x100_0000_01b3);
    }
    state
}
fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let (seconds, repeats) = match args.as_slice() {
        [] => (1usize, 3usize),
        [option, seconds, repeat_option, repeats]
            if option == "--seconds" && repeat_option == "--repeats" =>
        {
            (seconds.parse()?, repeats.parse()?)
        }
        _ => return Err("usage: profile_limiter [--seconds 1..10 --repeats 1..10]".into()),
    };
    if !(1..=10).contains(&seconds) || !(1..=10).contains(&repeats) {
        return Err("duration/repeats must be within 1..=10".into());
    }
    println!(
        "stage,signal,repeat,rate,channels,frames,processing_ms,maximum_block_ms,hash,input_peak_bits,output_peak_bits,maximum_reduction_bits"
    );
    for kind in ["quiet", "coherent", "independent", "transient", "rising"] {
        let input = signal(kind, seconds * 384_000);
        for repeat in 0..repeats {
            let mut detector = LinkedTruePeak::<8>::new();
            let start = Instant::now();
            for frame in &input {
                black_box(detector.push(*frame)?);
            }
            detector.finish()?;
            let elapsed = start.elapsed().as_secs_f64() * 1000.;
            println!(
                "detector,{kind},{repeat},384000,8,{}, {elapsed},0,0,{:x},0,0",
                input.len(),
                detector.peak().to_bits()
            );
            let mut limiter = LinkedLimiter::<8>::new(384_000, -1.)?;
            let mut elapsed = 0_f64;
            let mut maximum = 0_f64;
            let mut digest = 0u64;
            let mut frames = 0;
            for block in input.chunks(1024) {
                let start = Instant::now();
                let output = black_box(limiter.push(black_box(block))?);
                let ms = start.elapsed().as_secs_f64() * 1000.;
                elapsed += ms;
                maximum = maximum.max(ms);
                frames += output.len();
                digest = hash(digest, output);
            }
            let start = Instant::now();
            let tail = black_box(limiter.finish()?);
            elapsed += start.elapsed().as_secs_f64() * 1000.;
            frames += tail.len();
            digest = hash(digest, tail);
            assert_eq!(frames, input.len());
            let stats = limiter.stats();
            println!(
                "limiter,{kind},{repeat},384000,8,{frames},{elapsed},{maximum},{digest:x},{:x},{:x},{:x}",
                stats.input_peak_dbtp.to_bits(),
                stats.output_peak_dbtp.to_bits(),
                stats.maximum_reduction_db.to_bits()
            );
        }
    }
    Ok(())
}
