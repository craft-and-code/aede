//! Synthetic post-mix source profiling only; never opens an audio device.
use aede_dsp::effects::{Impulse, Pipeline, Profile};
use std::{error::Error, sync::Arc, time::Instant};
fn main() -> Result<(), Box<dyn Error>> {
    for (rate, length, chunk) in [
        (48000_u32, 4096, 512),
        (192000, 4096, 1),
        (192000, 65536, 1),
    ] {
        let mut taps = vec![0.; length];
        taps[0] = 0.8;
        taps[length - 1] = 0.1;
        let profile = Profile {
            ceiling_db: Some(-1.),
            crossfeed: 0.5,
            impulse: Some(Arc::new(Impulse::new(rate, 1, &taps)?)),
            ..Default::default()
        };
        let mut pipeline = Pipeline::new(rate, &profile)?;
        let seconds = 5_u32;
        let mut emitted = 0;
        let started = Instant::now();
        let mut maximum = 0_f64;
        let mut block = [[0.; 2]; 512];
        for start in (0..rate * seconds).step_by(chunk) {
            let count = ((rate * seconds - start) as usize).min(chunk);
            for (offset, frame) in block.iter_mut().take(count).enumerate() {
                let value = (std::f64::consts::TAU * 997. * f64::from(start + offset as u32)
                    / f64::from(rate))
                .sin() as f32
                    * 0.25;
                *frame = [value, -value];
            }
            let before = Instant::now();
            emitted += pipeline.push(&block[..count])?.len();
            maximum = maximum.max(before.elapsed().as_secs_f64());
        }
        let finishing = Instant::now();
        emitted += pipeline.finish()?.len();
        let finish_seconds = finishing.elapsed().as_secs_f64();
        let elapsed = started.elapsed().as_secs_f64();
        println!(
            "rate={rate} audio_seconds={seconds} taps={length} chunk={chunk} emitted={emitted} wall_seconds={elapsed:.6} finish_seconds={finish_seconds:.6} max_block_us={:.3}",
            maximum * 1e6
        );
    }
    Ok(())
}
