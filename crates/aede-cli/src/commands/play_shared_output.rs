//! Thin CLI dispatch: ordinary CPAL output or the SDK-owned strict integer engine.
use super::{DrainProgress, native::CpalOutput, route::NativeRequest};
use aede_core::playback::{
    exact_output::{ExactOutputFormat, ExactSampleRepresentation},
    format::{IntegerPcmFormat, PcmStreamFormat},
};
use std::{
    io::{self, Write},
    time::Duration,
};
pub(in crate::commands::play) enum NativeOutput {
    Cpal(Box<CpalOutput>),
    #[cfg(target_os = "macos")]
    Exact(Box<Exact>),
}
#[cfg(target_os = "macos")]
pub(in crate::commands::play) struct Exact {
    source: IntegerPcmFormat,
    request: NativeRequest,
    output: std::cell::RefCell<aede_audio::integer_output::StreamOutput>,
    sealed: bool,
    error: Option<String>,
}
#[cfg(target_os = "macos")]
impl Exact {
    fn with<T>(
        &self,
        f: impl FnOnce(&mut aede_audio::integer_output::StreamOutput) -> Result<T, String>,
    ) -> Result<T, String> {
        if let Some(e) = &self.error {
            return Err(e.clone());
        }
        let mut output = self
            .output
            .try_borrow_mut()
            .map_err(|_| "integer control operation is reentrant")?;
        f(&mut output)
    }
    fn poll(&self) -> Result<aede_audio::integer_output::Snapshot, String> {
        self.with(|o| o.poll_admitted(|| Ok(())))
    }
}
impl NativeOutput {
    pub(super) fn open(
        format: PcmStreamFormat,
        request: NativeRequest,
        ramp: u32,
        render: aede_audio::playback::RenderSettings,
    ) -> Result<Self, String> {
        CpalOutput::open(format, request, ramp, render).map(|o| Self::Cpal(Box::new(o)))
    }
    pub(super) fn open_exact(
        source: IntegerPcmFormat,
        request: NativeRequest,
        render: aede_audio::playback::RenderSettings,
    ) -> Result<Self, String> {
        #[cfg(target_os = "macos")]
        {
            render.validate()?;
            if render
                .output_rate
                .is_some_and(|r| r != source.sample_rate())
                || render.quality != aede_dsp::ResamplingQuality::Standard
            {
                return Err(
                    "strict integer output refuses rate conversion and resampling quality controls"
                        .into(),
                );
            }
            let device = request
                .device
                .as_ref()
                .ok_or("strict output needs an explicit CoreAudio device")?
                .to_string();
            let (host, id) = device
                .split_once(':')
                .ok_or("strict output needs a native device ID")?;
            if !host.eq_ignore_ascii_case("coreaudio") {
                return Err("strict macOS output needs CoreAudio".into());
            }
            let output = aede_audio::integer_output::StreamOutput::open(
                source,
                &format!("coreaudio:{id}"),
                aede_audio::integer_output::Settings {
                    buffer_ms: render.buffer_ms,
                    prefill_ms: render.buffer_ms / 5,
                },
            )?;
            Ok(Self::Exact(Box::new(Exact {
                source,
                request,
                output: std::cell::RefCell::new(output),
                sealed: false,
                error: None,
            })))
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = render;
            CpalOutput::open_exact(source, request).map(|o| Self::Cpal(Box::new(o)))
        }
    }
    pub(super) fn request(&self) -> &NativeRequest {
        match self {
            Self::Cpal(o) => o.request(),
            #[cfg(target_os = "macos")]
            Self::Exact(o) => &o.request,
        }
    }
    pub(super) fn exact_needs_reopen(&self, f: IntegerPcmFormat) -> Result<bool, String> {
        match self {
            Self::Cpal(o) => o.exact_needs_reopen(f),
            #[cfg(target_os = "macos")]
            Self::Exact(o) => {
                o.poll()?;
                Ok(o.source != f || o.sealed)
            }
        }
    }
    /// The CLI hands off source integers; this format describes its canonical
    /// software queue. Actual hardware representation is admitted separately by the SDK.
    pub(super) fn exact_format(&self) -> Result<ExactOutputFormat, String> {
        match self {
            Self::Cpal(o) => o.exact_format(),
            #[cfg(target_os = "macos")]
            Self::Exact(o) => ExactOutputFormat::new(
                o.source.sample_rate(),
                o.source.layout(),
                ExactSampleRepresentation::Signed32Le,
                Some(32),
            )
            .map_err(|e| e.to_string()),
        }
    }
    pub(super) fn format(&self) -> PcmStreamFormat {
        match self {
            Self::Cpal(o) => o.format(),
            #[cfg(target_os = "macos")]
            Self::Exact(o) => o.source.pcm_format(),
        }
    }
    pub(super) fn can_reuse(&self, f: PcmStreamFormat) -> bool {
        match self {
            Self::Cpal(o) => o.can_reuse(f),
            #[cfg(target_os = "macos")]
            Self::Exact(_) => false,
        }
    }
    pub(super) fn input_closed(&self) -> bool {
        match self {
            Self::Cpal(o) => o.input_closed(),
            #[cfg(target_os = "macos")]
            Self::Exact(o) => o.sealed,
        }
    }
    pub(super) fn drain_progress(&self) -> Result<DrainProgress, String> {
        match self {
            Self::Cpal(o) => o.drain_progress(),
            #[cfg(target_os = "macos")]
            Self::Exact(o) => {
                let s = o.poll()?;
                Ok(DrainProgress {
                    drained: s.completed,
                    consumed_frames: Some(s.consumed_frames),
                })
            }
        }
    }
    pub(super) fn consumed_frames(&self) -> u64 {
        match self {
            Self::Cpal(o) => o.consumed_frames(),
            #[cfg(target_os = "macos")]
            Self::Exact(o) => o.output.borrow().snapshot().consumed_frames,
        }
    }
    pub(super) fn host_tail(&self) -> Duration {
        match self {
            Self::Cpal(o) => o.host_tail(),
            #[cfg(target_os = "macos")]
            Self::Exact(_) => Duration::ZERO,
        }
    }
    pub(super) fn integer_description(&self) -> Option<&'static str> {
        match self {
            Self::Cpal(o) => o.integer_description(),
            #[cfg(target_os = "macos")]
            Self::Exact(_) => {
                Some("source-depth integer queue; dedicated signed integer HAL output")
            }
        }
    }
    pub(super) fn stage_description(&self) -> &'static str {
        match self {
            Self::Cpal(o) => o.stage_description(),
            #[cfg(target_os = "macos")]
            Self::Exact(_) => {
                "shared strict integer engine; native format checked at startup; no DSP or dither"
            }
        }
    }
    pub(super) fn check(&self) -> Result<(), String> {
        match self {
            Self::Cpal(o) => o.check(),
            #[cfg(target_os = "macos")]
            Self::Exact(o) => o.poll().map(|_| ()),
        }
    }
    pub(super) fn pause(&self) -> Result<(), String> {
        match self {
            Self::Cpal(o) => o.pause(),
            #[cfg(target_os = "macos")]
            Self::Exact(o) => o.with(|s| {
                s.pause(true);
                Ok(())
            }),
        }
    }
    pub(super) fn resume(&self) -> Result<(), String> {
        match self {
            Self::Cpal(o) => o.resume(),
            #[cfg(target_os = "macos")]
            Self::Exact(o) => o.with(|s| {
                s.pause(false);
                Ok(())
            }),
        }
    }
    pub(super) fn ensure_started(&self) -> Result<(), String> {
        match self {
            Self::Cpal(o) => o.ensure_started(),
            #[cfg(target_os = "macos")]
            Self::Exact(o) => o.poll().map(|_| ()),
        }
    }
    pub(super) fn close_input(&mut self) {
        match self {
            Self::Cpal(o) => o.close_input(),
            #[cfg(target_os = "macos")]
            Self::Exact(o) => {
                if !o.sealed {
                    o.error = o.with(|s| s.finish()).err();
                    o.sealed = true;
                }
            }
        }
    }
    pub(super) fn finish(&mut self) -> Result<(), String> {
        match self {
            Self::Cpal(o) => o.finish(),
            #[cfg(target_os = "macos")]
            Self::Exact(o) => {
                if !o.poll()?.completed {
                    return Err("integer output must drain and restore before finalization".into());
                }
                o.with(|s| s.close())
            }
        }
    }
    pub(super) fn abort(self) -> Result<(), String> {
        match self {
            Self::Cpal(o) => o.abort(),
            #[cfg(target_os = "macos")]
            Self::Exact(o) => o.with(|s| s.close()),
        }
    }
    pub(super) fn write_samples(&mut self, samples: &[f32]) -> io::Result<usize> {
        match self {
            Self::Cpal(o) => o.write_samples(samples),
            #[cfg(target_os = "macos")]
            Self::Exact(_) => Err(io::Error::other(
                "strict integer output refuses float samples",
            )),
        }
    }
    pub(super) fn write_exact(&mut self, samples: &[i32]) -> io::Result<usize> {
        match self {
            Self::Cpal(o) => o.write_exact(samples),
            #[cfg(target_os = "macos")]
            Self::Exact(o) => o
                .with(|s| {
                    s.poll_admitted(|| Ok(()))?;
                    let n = s.write(samples)?;
                    s.poll_admitted(|| Ok(()))?;
                    Ok(n)
                })
                .and_then(|n| {
                    if n == 0 {
                        Err("would block".into())
                    } else {
                        Ok(n)
                    }
                })
                .map_err(|e| {
                    if e == "would block" {
                        io::ErrorKind::WouldBlock.into()
                    } else {
                        io::Error::other(e)
                    }
                }),
        }
    }
}
impl Write for NativeOutput {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        match self {
            Self::Cpal(o) => o.write(bytes),
            #[cfg(target_os = "macos")]
            Self::Exact(_) => Err(io::Error::other(
                "strict integer output refuses untyped PCM",
            )),
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Cpal(o) => o.flush(),
            #[cfg(target_os = "macos")]
            Self::Exact(o) => o.poll().map(|_| ()).map_err(io::Error::other),
        }
    }
}
