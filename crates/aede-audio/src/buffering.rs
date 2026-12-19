//! One startup/recovery policy shared by sample queues and stereo transport transitions.
pub(crate) struct BufferGate {
    reserve: usize,
    seek_reserve: Option<usize>,
    buffering: bool,
    rebuffering: bool,
}
impl BufferGate {
    pub fn new(reserve: usize) -> Self {
        Self {
            reserve,
            seek_reserve: None,
            buffering: true,
            rebuffering: false,
        }
    }
    pub fn set_reserve(&mut self, reserve: usize) -> Result<(), &'static str> {
        if reserve == 0 {
            return Err("PCM reserve must contain frames");
        }
        self.reserve = reserve;
        Ok(())
    }
    pub fn ready(&mut self, available: usize, finished: bool, minimum_frames: usize) -> bool {
        let reserve = self
            .seek_reserve
            .unwrap_or(self.reserve)
            .min(self.reserve)
            .max(minimum_frames);
        if self.buffering && available < reserve && !finished {
            return false;
        }
        self.buffering = false;
        self.seek_reserve = None;
        self.rebuffering = false;
        true
    }
    pub fn rebuffering(&self) -> bool {
        self.rebuffering
    }
    pub fn starved(&mut self) {
        self.seek_reserve = None;
        self.buffering = true;
        self.rebuffering = true;
    }
    /// Only an acknowledged explicit reset gets a short first reserve.
    /// Starvation always restores the configured full recovery margin.
    pub fn restart_after_seek(&mut self, frames: usize) {
        self.restart();
        self.seek_reserve = Some(frames.max(1));
    }
    pub fn restart(&mut self) {
        self.seek_reserve = None;
        self.buffering = true;
        self.rebuffering = false;
    }
}
