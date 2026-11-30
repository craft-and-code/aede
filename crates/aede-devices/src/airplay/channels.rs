//! Peer-bound timing and authenticated event replies required by an AirPlay 2 URL session.
use super::{crypto, wire::Wire};
use std::{
    net::{Ipv4Addr, UdpSocket},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
pub(super) struct Channels {
    pub(super) port: u16,
    stop: Arc<AtomicBool>,
    error: Arc<Mutex<Option<String>>>,
    playback: Arc<Mutex<super::queue::Events>>,
    workers: Vec<JoinHandle<()>>,
}
fn ntp() -> Result<[u8; 8], String> {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| "AirPlay clock unavailable")?;
    let seconds = elapsed
        .as_secs()
        .checked_add(2_208_988_800)
        .ok_or("AirPlay clock overflow")? as u32;
    let fraction = ((u64::from(elapsed.subsec_nanos()) << 32) / 1_000_000_000) as u32;
    let mut time = [0; 8];
    time[..4].copy_from_slice(&seconds.to_be_bytes());
    time[4..].copy_from_slice(&fraction.to_be_bytes());
    Ok(time)
}
fn timing_reply(data: &[u8]) -> Result<[u8; 32], String> {
    if data.len() != 32 || data[0] != 0x80 || data[1] & 0x7f != 0x52 {
        return Err("invalid AirPlay timing packet".into());
    }
    let now = ntp()?;
    let mut reply = [0; 32];
    reply[..4].copy_from_slice(&[data[0], 0xd3, 0, 7]);
    reply[8..16].copy_from_slice(&data[24..32]);
    reply[16..24].copy_from_slice(&now);
    reply[24..].copy_from_slice(&now);
    Ok(reply)
}
impl Channels {
    pub(super) fn start(bind: Ipv4Addr, peer: Ipv4Addr) -> Result<Self, String> {
        let socket =
            UdpSocket::bind((bind, 0)).map_err(|_| "AirPlay timing listener unavailable")?;
        socket
            .set_read_timeout(Some(Duration::from_millis(100)))
            .map_err(|_| "AirPlay timing timeout unavailable")?;
        let port = socket
            .local_addr()
            .map_err(|_| "AirPlay timing address unavailable")?
            .port();
        let stop = Arc::new(AtomicBool::new(false));
        let held = stop.clone();
        let worker = thread::Builder::new()
            .name("airplay-timing".into())
            .spawn(move || {
                let mut bytes = [0; 33];
                let mut window = Instant::now();
                let mut budget = 64;
                while !held.load(Ordering::Acquire) {
                    if window.elapsed() >= Duration::from_secs(1) {
                        window = Instant::now();
                        budget = 64;
                    }
                    if let Ok((count, address)) = socket.recv_from(&mut bytes) {
                        if address.ip() != peer || budget == 0 {
                            continue;
                        }
                        budget -= 1;
                        if let Ok(reply) = timing_reply(&bytes[..count]) {
                            let _ = socket.send_to(&reply, address);
                        }
                    }
                }
            })
            .map_err(|_| "AirPlay timing worker unavailable")?;
        Ok(Self {
            port,
            stop,
            error: Arc::new(Mutex::new(None)),
            playback: Arc::new(Mutex::new(super::queue::Events::default())),
            workers: vec![worker],
        })
    }
    pub(super) fn events(
        &mut self,
        bind: Ipv4Addr,
        peer: Ipv4Addr,
        port: u16,
        secret: &[u8],
        cancelled: Arc<AtomicBool>,
    ) -> Result<(), String> {
        if port == 0 {
            return Err("invalid AirPlay event port".into());
        }
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut wire = loop {
            super::cancelled(&cancelled)?;
            // Startup cancellation is separate from the session channels' lifetime: the
            // receiver may still require timing/events while acknowledging owned Stop.
            match Wire::connect(bind, &format!("{peer}:{port}"), self.stop.clone()) {
                Ok(wire) => break wire,
                Err(e) => {
                    super::cancelled(&cancelled)?;
                    if Instant::now() >= deadline {
                        return Err(e);
                    }
                    thread::sleep(Duration::from_millis(100));
                }
            }
        };
        super::cancelled(&cancelled)?;
        // The receiver's event stream reverses the control-channel read/write labels.
        // pyatv 0.18.0 AirPlayV2._setup_base supplies READ as the sender's output key.
        wire.encrypt(
            crypto::derive(secret, b"Events-Salt", b"Events-Read-Encryption-Key")?,
            crypto::derive(secret, b"Events-Salt", b"Events-Write-Encryption-Key")?,
        )?;
        let stop = self.stop.clone();
        let error = self.error.clone();
        let playback = self.playback.clone();
        self.workers.push(
            thread::Builder::new()
                .name("airplay-events".into())
                .spawn(move || {
                    while !stop.load(Ordering::Acquire) {
                        let result = wire.event().and_then(|body| {
                            if let Some(body) = body {
                                playback
                                    .lock()
                                    .map_err(|_| "AirPlay event state unavailable")?
                                    .observe(&body)?;
                            }
                            Ok(())
                        });
                        if let Err(e) = result {
                            if !stop.load(Ordering::Acquire)
                                && let Ok(mut error) = error.lock()
                            {
                                *error = Some(e);
                            }
                            break;
                        }
                    }
                })
                .map_err(|_| "AirPlay event worker unavailable")?,
        );
        Ok(())
    }
    pub(super) fn check(&self) -> Result<(), String> {
        if let Some(error) = self
            .error
            .lock()
            .map_err(|_| "AirPlay event state unavailable")?
            .as_ref()
        {
            return Err(error.clone());
        }
        Ok(())
    }
    pub(super) fn playback(&self) -> Result<super::queue::Events, String> {
        self.check()?;
        self.playback
            .lock()
            .map(|value| *value)
            .map_err(|_| "AirPlay event state unavailable".into())
    }
}
impl Drop for Channels {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}
#[cfg(test)]
#[path = "channels_tests.rs"]
mod tests;
