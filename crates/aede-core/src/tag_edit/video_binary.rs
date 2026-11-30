//! Bounded metadata I/O; protected ranges are hashed with their original positions.
use aede_audio::integrity::TransportDigest;
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
};
pub(super) const MAX_META: u64 = 16 * 1024 * 1024;
pub(super) fn read(file: &mut File, at: u64, length: u64) -> Result<Vec<u8>, String> {
    if length > MAX_META {
        return Err("video metadata exceeds 16 MiB".into());
    }
    file.seek(SeekFrom::Start(at)).map_err(|e| e.to_string())?;
    let mut data = vec![0; length as usize];
    file.read_exact(&mut data).map_err(|e| e.to_string())?;
    Ok(data)
}
pub(super) fn write(file: &mut File, at: u64, data: &[u8]) -> Result<(), String> {
    file.seek(SeekFrom::Start(at))
        .and_then(|_| file.write_all(data))
        .map_err(|e| e.to_string())
}
pub(super) fn hash(
    file: &mut File,
    start: u64,
    end: u64,
    hash: &mut TransportDigest,
) -> Result<(), String> {
    hash.push(0, &start.to_le_bytes())?;
    hash.push(0, &(end - start).to_le_bytes())?;
    file.seek(SeekFrom::Start(start))
        .map_err(|e| e.to_string())?;
    let mut remaining = end - start;
    let mut buffer = [0; 65536];
    while remaining != 0 {
        let n = remaining.min(buffer.len() as u64) as usize;
        file.read_exact(&mut buffer[..n])
            .map_err(|e| e.to_string())?;
        hash.push(0, &buffer[..n])?;
        remaining -= n as u64;
    }
    Ok(())
}
