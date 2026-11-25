//! Approved foreign calls, owning handles and their synchronous buffer contracts.
use super::io::{Abi, Reader};
use super::{Error, Info, Kind, Result};
use std::{ffi::c_void, fs::File, ptr::NonNull, sync::Mutex};
// libmpcdec r475 lazily initializes legacy shared lookup tables. Serialize its
// complete API boundary, including creation/destruction, rather than race them.
static MPC: Mutex<()> = Mutex::new(());
#[repr(C)]
#[derive(Default)]
struct Properties {
    rate: u32,
    channels: u32,
    bits: u32,
    floating: u32,
    lossless: u32,
    mask: u32,
    frames: i64,
}
unsafe extern "C" {
    fn aede_wv_open(reader: *mut Abi, correction: *mut Abi, info: *mut Properties) -> *mut c_void;
    fn aede_wv_decode(handle: *mut c_void, out: *mut i32, frames: u32) -> i32;
    fn aede_wv_close(handle: *mut c_void);
    fn aede_mpc_open(reader: *mut Abi, info: *mut Properties) -> *mut c_void;
    fn aede_mpc_decode(handle: *mut c_void, out: *mut f32, capacity: u32) -> i32;
    fn aede_mpc_close(handle: *mut c_void);
}
pub(super) struct Codec {
    handle: NonNull<c_void>,
    reader: Reader,
    correction: Option<Reader>,
    pub info: Info,
    floating: bool,
    precision: u32,
    raw: Vec<i32>,
    digest: Option<Box<super::wavpack_digest::Verifier>>,
}
// Each handle is exclusively owned, never Sync, and closes before its Reader.
// WavPack contexts have no shared codec state; all Musepack calls take MPC.
unsafe impl Send for Codec {}
impl Codec {
    pub fn open(file: File, correction: Option<File>, kind: Kind) -> Result<Self> {
        let mut reader = Reader::new(file)?;
        let mut correction = correction.map(Reader::new).transpose()?;
        let correction_pointer = correction
            .as_mut()
            .map_or(std::ptr::null_mut(), |r| r.abi.as_mut());
        let mut properties = Properties::default();
        let guard = if kind == Kind::Musepack {
            Some(
                MPC.lock()
                    .map_err(|_| Error("Musepack lock poisoned".into()))?,
            )
        } else {
            None
        };
        // SAFETY: both boxes have stable addresses, valid for the entire foreign
        // handle lifetime. The API initializes Properties without retaining it.
        let raw = unsafe {
            match kind {
                Kind::WavPack => {
                    aede_wv_open(reader.abi.as_mut(), correction_pointer, &mut properties)
                }
                Kind::Musepack => aede_mpc_open(reader.abi.as_mut(), &mut properties),
                _ => return Err(Error("wrong native codec factory".into())),
            }
        };
        drop(guard);
        let handle = NonNull::new(raw)
            .ok_or_else(|| Error(format!("{} native open failed", kind.label())))?;
        let bits =
            (properties.floating == 0 && properties.lossless != 0).then_some(properties.bits);
        let info = Info {
            kind,
            sample_rate: properties.rate,
            channels: properties.channels as usize,
            channel_mask: if properties.mask != 0 {
                Some(properties.mask)
            } else {
                match properties.channels {
                    1 => Some(4),
                    2 => Some(3),
                    _ => None,
                }
            },
            bits,
            frames: u64::try_from(properties.frames).ok(),
        };
        let codec = Self {
            handle,
            reader,
            correction,
            info,
            floating: properties.floating != 0,
            precision: properties.bits,
            raw: Vec::new(),
            digest: None,
        };
        codec.reader.checked()?;
        codec.info.validate()?;
        if kind == Kind::WavPack && !(1..=32).contains(&codec.precision) {
            return Err(Error("invalid WavPack precision".into()));
        }
        if codec.info.frames.is_none() {
            return Err(Error("native profile requires a known frame count".into()));
        }
        Ok(codec)
    }
    pub fn admit_digest(&mut self, metadata: super::wavpack_metadata::DigestMetadata) {
        self.digest = Some(Box::new(super::wavpack_digest::Verifier::new(
            metadata,
            self.info.bits.is_some() && !self.floating,
            self.precision,
        )));
    }
    pub fn digest(&self) -> crate::integrity::DigestEvidence {
        self.digest
            .as_ref()
            .map_or_else(crate::integrity::DigestEvidence::unsupported, |d| {
                d.evidence()
            })
    }
    pub fn next(&mut self, current: &mut impl FnMut() -> Result<()>) -> Result<Vec<f64>> {
        if self.info.kind == Kind::Musepack {
            let mut pcm = vec![0.0; 4608];
            let mut empty = 0usize;
            let frames = loop {
                current()?;
                let guard = MPC
                    .lock()
                    .map_err(|_| Error("Musepack lock poisoned".into()))?;
                // SAFETY: MPC_DECODER_BUFFER_LENGTH writable floats, exclusively
                // owned handle; zero-output pre-roll is distinct from EOF.
                let frames = unsafe {
                    aede_mpc_decode(self.handle.as_ptr(), pcm.as_mut_ptr(), pcm.len() as u32)
                };
                drop(guard);
                self.reader.checked()?;
                if let Some(correction) = &self.correction {
                    correction.checked()?;
                }
                current()?;
                if frames != -2 {
                    break frames;
                }
                empty += 1;
                if empty > 65536 {
                    return Err(Error("Musepack empty-frame budget exceeded".into()));
                }
            };
            self.reader.checked()?;
            if let Some(correction) = &self.correction {
                correction.checked()?;
            }
            let count = usize::try_from(frames)
                .ok()
                .and_then(|n| n.checked_mul(self.info.channels))
                .filter(|n| *n <= pcm.len())
                .ok_or_else(|| Error("Musepack packet failed".into()))?;
            pcm.truncate(count);
            return Ok(pcm.into_iter().map(f64::from).collect());
        }
        self.raw.resize(4096 * self.info.channels, 0);
        // SAFETY: requested frames * admitted channel count equals raw.len().
        let frames = unsafe { aede_wv_decode(self.handle.as_ptr(), self.raw.as_mut_ptr(), 4096) };
        self.reader.checked()?;
        if let Some(correction) = &self.correction {
            correction.checked()?;
        }
        let count = usize::try_from(frames)
            .ok()
            .and_then(|n| n.checked_mul(self.info.channels))
            .filter(|n| *n <= self.raw.len())
            .ok_or_else(|| Error("WavPack packet/CRC failed".into()))?;
        if let Some(digest) = &mut self.digest {
            digest.push(&self.raw[..count])?;
        }
        let scale = 2.0f64.powi(self.precision as i32 - 1);
        Ok(self.raw[..count]
            .iter()
            .map(|v| {
                if self.floating {
                    f64::from(f32::from_bits(*v as u32))
                } else {
                    f64::from(*v) / scale
                }
            })
            .collect())
    }
}
impl Drop for Codec {
    fn drop(&mut self) {
        if self.info.kind == Kind::Musepack {
            if let Ok(_lock) = MPC.lock() {
                // SAFETY: uniquely owned live handle; reader is still alive.
                unsafe { aede_mpc_close(self.handle.as_ptr()) };
            }
        } else {
            // SAFETY: uniquely owned live handle; reader is still alive.
            unsafe { aede_wv_close(self.handle.as_ptr()) };
        }
    }
}
