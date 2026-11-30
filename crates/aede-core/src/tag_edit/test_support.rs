use std::{
    fs,
    sync::atomic::{AtomicU64, Ordering},
};
pub(super) struct Fixture(pub(super) std::path::PathBuf);
impl Fixture {
    pub(super) fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "aede-tag-editor-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&p).unwrap();
        let mut wav = Vec::new();
        wav.extend(b"RIFF");
        wav.extend(836_u32.to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16_u32.to_le_bytes());
        wav.extend(1_u16.to_le_bytes());
        wav.extend(2_u16.to_le_bytes());
        wav.extend(48000_u32.to_le_bytes());
        wav.extend(192000_u32.to_le_bytes());
        wav.extend(4_u16.to_le_bytes());
        wav.extend(16_u16.to_le_bytes());
        wav.extend(b"data");
        wav.extend(800_u32.to_le_bytes());
        for i in 0..400_i16 {
            wav.extend(i.wrapping_mul(71).to_le_bytes());
        }
        fs::write(p.join("track.wav"), wav).unwrap();
        Self(p)
    }
    pub(super) fn path(&self) -> std::path::PathBuf {
        self.0.join("track.wav")
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
