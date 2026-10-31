//! One startup/recovery policy shared by sample queues and stereo transport transitions.
pub(crate) struct BufferGate {
    reserve: usize,
    buffering: bool,
    rebuffering: bool,
}
impl BufferGate {
    pub fn new(reserve: usize) -> Self {
        Self {
            reserve,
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
    pub fn ready(&mut self, available: usize, finished: bool) -> bool {
        if self.buffering && available < self.reserve && !finished {
            return false;
        }
        self.buffering = false;
        self.rebuffering = false;
        true
    }
    pub fn rebuffering(&self) -> bool {
        self.rebuffering
    }
    pub fn starved(&mut self) {
        self.buffering = true;
        self.rebuffering = true;
    }
    pub fn restart(&mut self) {
        self.buffering = true;
        self.rebuffering = false;
    }
}
