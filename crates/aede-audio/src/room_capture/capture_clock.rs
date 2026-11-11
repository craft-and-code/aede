//! Input timestamps and samples stay paired; callback scheduling does not define sample time.
pub(super) const QUEUE_FRAMES: usize = 48000;
const RATE: u128 = 48000;
const SECOND: u128 = 1_000_000_000;
const INVALID_CLOCK: &str = "Microphone capture timestamps are unavailable or discontinuous.";
#[derive(Clone, Copy)]
pub(super) struct Block {
    pub frames: usize,
    pub capture: cpal::StreamInstant,
}
#[derive(Default)]
pub(super) struct Clock {
    previous: Option<Block>,
}
impl Clock {
    pub fn observe(&mut self, block: Block) -> Result<(), String> {
        if block.frames == 0 {
            return Err(INVALID_CLOCK.into());
        }
        if let Some(previous) = self.previous {
            let delta = block
                .capture
                .checked_duration_since(previous.capture)
                .filter(|delta| !delta.is_zero())
                .ok_or(INVALID_CLOCK)?;
            // One sample admits timestamp rounding without treating a missing block as audio.
            if (delta.as_nanos() * RATE).abs_diff(previous.frames as u128 * SECOND) > SECOND {
                return Err(INVALID_CLOCK.into());
            }
        }
        self.previous = Some(block);
        Ok(())
    }
    pub fn collect(
        &mut self,
        queue: &mut rtrb::Consumer<f32>,
        blocks: &mut rtrb::Consumer<Block>,
        samples: &mut Vec<f32>,
    ) -> Result<(), String> {
        while let Ok(block) = blocks.pop() {
            if samples.len().saturating_add(block.frames) > 240000 {
                return Err("Microphone clock exceeded the measurement budget.".into());
            }
            self.observe(block)?;
            for _ in 0..block.frames {
                samples.push(
                    queue
                        .pop()
                        .map_err(|_| "Incomplete microphone capture block.")?,
                );
            }
        }
        Ok(())
    }
    pub fn finish(
        &self,
        now: cpal::StreamInstant,
        queue: &rtrb::Consumer<f32>,
    ) -> Result<(), String> {
        if !queue.is_empty() {
            return Err("Incomplete microphone capture block.".into());
        }
        let previous = self.previous.ok_or(INVALID_CLOCK)?;
        let elapsed = now
            .checked_duration_since(previous.capture)
            .ok_or(INVALID_CLOCK)?;
        let age = (elapsed.as_nanos() * RATE)
            .checked_sub(previous.frames as u128 * SECOND)
            .ok_or(INVALID_CLOCK)?;
        // The existing queue capacity is also the protocol's maximum final sample age.
        if age > QUEUE_FRAMES as u128 * SECOND {
            return Err("Microphone capture stopped before the measurement finished.".into());
        }
        Ok(())
    }
}
#[cfg(test)]
#[path = "capture_clock_tests.rs"]
mod tests;
