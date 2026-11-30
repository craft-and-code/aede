//! Caller-owned bounded fixture; creation is excluded from decode/processing measurements.
use super::*;
use std::{
    fs::{File, OpenOptions},
    io::{BufWriter, Write},
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};
struct Temporary(PathBuf);
impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
fn fixture() -> Result<(Temporary, File), String> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    for attempt in 0..128 {
        let path = std::env::temp_dir().join(format!(
            "aede-bench-{}-{stamp}-{attempt}.wav",
            std::process::id()
        ));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&path) {
            Ok(file) => {
                return Ok((Temporary(path), file));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    Err("benchmark temporary namespace exhausted".into())
}
/// One second of float64 WAV at the observed clock/layout, not the original file's codec.
pub fn run_synthetic(
    format: PcmFormat,
    settings: &Settings,
    mut current: impl FnMut() -> Result<(), String>,
) -> Result<Value, String> {
    current()?;
    let (temporary, file) = fixture()?;
    let mut writer = BufWriter::new(file);
    let channels = format.channels();
    let size = format.sample_rate() * u32::from(channels) * 8;
    let mut header = b"RIFF".to_vec();
    header.extend((60 + size).to_le_bytes());
    header.extend(b"WAVEfmt ");
    header.extend(40u32.to_le_bytes());
    header.extend(0xfffeu16.to_le_bytes());
    header.extend(channels.to_le_bytes());
    header.extend(format.sample_rate().to_le_bytes());
    header.extend((format.sample_rate() * u32::from(channels) * 8).to_le_bytes());
    header.extend((channels * 8).to_le_bytes());
    header.extend(64u16.to_le_bytes());
    header.extend(22u16.to_le_bytes());
    header.extend(64u16.to_le_bytes());
    header.extend(
        format
            .layout()
            .mask()
            .ok_or("unknown synthetic speakers")?
            .to_le_bytes(),
    );
    header.extend([3, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113]);
    header.extend(b"data");
    header.extend(size.to_le_bytes());
    writer.write_all(&header).map_err(|e| e.to_string())?;
    for frame in 0..format.sample_rate() {
        if frame % 1024 == 0 {
            current()?;
        }
        let value = (std::f64::consts::TAU * 997. * f64::from(frame)
            / f64::from(format.sample_rate()))
        .sin()
            * 0.95;
        for channel in 0..channels {
            writer
                .write_all(&(if channel % 2 == 0 { value } else { -value }).to_le_bytes())
                .map_err(|e| e.to_string())?;
        }
    }
    writer.flush().map_err(|e| e.to_string())?;
    drop(writer);
    let mut result = run(&temporary.0, settings, &mut current)?;
    result["fixture"] = json!("one_second_float64_wav");
    result["signal"] = json!("997hz_0.95_peak");
    Ok(result)
}
