//! Re-encode validated original PCM through Aède's reference FLAC encoder.

use std::ffi::{c_int, c_uint, c_void};
use std::fmt;
use std::fs::File;
use std::io::{self, Seek, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::NonNull;

use super::{Error, FlacDecoder, decode_error};

const INPUT_FRAMES: usize = 8192;
type WriteFrame = extern "C" fn(*mut c_void, *const u8, usize, c_uint) -> c_int;

unsafe extern "C" {
    fn aede_flac_source_encoder_new(rate: c_uint, channels: c_uint, bits: c_uint) -> *mut c_void;
    fn aede_flac_source_encoder_push(
        encoder: *mut c_void,
        samples: *const i32,
        frames: usize,
        write: WriteFrame,
        user: *mut c_void,
    ) -> c_int;
    fn aede_flac_encoder_finish(
        encoder: *mut c_void,
        write: WriteFrame,
        user: *mut c_void,
    ) -> c_int;
    fn aede_flac_encoder_streaminfo(encoder: *mut c_void, out: *mut u8, size: usize) -> c_int;
    fn aede_flac_encoder_free(encoder: *mut c_void);
}

/// Failure while re-encoding an original native FLAC stream.
#[derive(Debug)]
pub enum FlacReencodeError {
    /// The input is not a complete supported native FLAC stream.
    Decode(Error),
    /// Reading or writing through the caller's descriptors failed.
    Io(io::Error),
    /// The native encoder refused the stream or produced an inconsistent digest.
    Encode(&'static str),
    /// The caller stopped the operation.
    Cancelled,
}

impl fmt::Display for FlacReencodeError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Decode(error) => error.fmt(out),
            Self::Io(error) => error.fmt(out),
            Self::Encode(reason) => write!(out, "FLAC encoding failed: {reason}"),
            Self::Cancelled => out.write_str("cancelled"),
        }
    }
}

impl std::error::Error for FlacReencodeError {}

impl From<Error> for FlacReencodeError {
    fn from(error: Error) -> Self {
        Self::Decode(error)
    }
}

impl From<io::Error> for FlacReencodeError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

struct Encoder(NonNull<c_void>);

impl Drop for Encoder {
    fn drop(&mut self) {
        // SAFETY: this wrapper owns the non-null handle exclusively.
        unsafe { aede_flac_encoder_free(self.0.as_ptr()) };
    }
}

struct Output<'a> {
    file: &'a mut File,
    error: Option<io::Error>,
}

extern "C" fn write_frame(user: *mut c_void, data: *const u8, size: usize, _: c_uint) -> c_int {
    // SAFETY: the encoder invokes the callback synchronously and lends these
    // bytes until it returns. The Rust caller supplies a live Output pointer.
    let output = unsafe { &mut *user.cast::<Output<'_>>() };
    let bytes = unsafe { std::slice::from_raw_parts(data, size) };
    if let Err(error) = output.file.write_all(bytes) {
        output.error = Some(error);
        return 0;
    }
    1
}

fn check_cancelled(cancelled: &dyn Fn() -> bool) -> Result<(), FlacReencodeError> {
    if cancelled() {
        return Err(FlacReencodeError::Cancelled);
    }
    Ok(())
}

/// Encode FLAC frames to the caller's staged file at its current position and
/// return the final STREAMINFO payload. The caller owns container metadata and
/// replacement. Both codecs use the original clock, channel order and PCM depth.
pub fn reencode_flac_frames(
    mut input: File,
    output: &mut File,
    cancelled: &dyn Fn() -> bool,
) -> Result<[u8; 34], FlacReencodeError> {
    check_cancelled(cancelled)?;
    input.rewind()?;
    let mut source = catch_unwind(AssertUnwindSafe(|| {
        FlacDecoder::<i32>::open_file_inner(input)
    }))
    .unwrap_or_else(|_| Err(decode_error("FLAC decoder rejected a malformed header")))?
    .filter(|stream| stream.native_container)
    .ok_or_else(|| decode_error("not a supported native FLAC stream"))?;
    source.decoder.enable_md5();
    let channels = usize::from(source.channels);
    // SAFETY: the constructor owns its allocations and returns null on error.
    let handle = unsafe {
        aede_flac_source_encoder_new(
            source.sample_rate,
            source.channels.into(),
            source.bits_per_sample,
        )
    };
    let encoder = Encoder(
        NonNull::new(handle).ok_or(FlacReencodeError::Encode("unsupported source format"))?,
    );
    let mut sink = Output {
        file: output,
        error: None,
    };
    let user = (&mut sink as *mut Output<'_>).cast::<c_void>();
    let handle = encoder.0.as_ptr();
    loop {
        check_cancelled(cancelled)?;
        let Some(samples) = source.next_chunk()? else {
            break;
        };
        for block in samples.chunks(INPUT_FRAMES * channels) {
            check_cancelled(cancelled)?;
            // SAFETY: decoded PCM is interleaved and frame aligned. Neither
            // the PCM pointer nor the callback context is retained by C.
            let ok = unsafe {
                aede_flac_source_encoder_push(
                    handle,
                    block.as_ptr(),
                    block.len() / channels,
                    write_frame,
                    user,
                )
            };
            if ok == 0 {
                return Err(sink.error.take().map_or(
                    FlacReencodeError::Encode("could not write audio frames"),
                    Into::into,
                ));
            }
        }
    }
    check_cancelled(cancelled)?;
    if source.decoded_frames == 0 {
        return Err(decode_error("FLAC stream contains no audio frames").into());
    }
    // SAFETY: as for push, the callback context is only borrowed for this call.
    if unsafe { aede_flac_encoder_finish(handle, write_frame, user) } == 0 {
        return Err(sink.error.take().map_or(
            FlacReencodeError::Encode("could not finish the stream"),
            Into::into,
        ));
    }
    let mut streaminfo = [0; 34];
    // SAFETY: the output buffer is exactly the native entry point's required size.
    let ok =
        unsafe { aede_flac_encoder_streaminfo(handle, streaminfo.as_mut_ptr(), streaminfo.len()) };
    if ok == 0
        || source
            .decoder
            .decoded_md5()
            .as_ref()
            .is_none_or(|md5| streaminfo[18..] != md5[..])
    {
        return Err(FlacReencodeError::Encode(
            "output MD5 differs from the original audio",
        ));
    }
    Ok(streaminfo)
}
