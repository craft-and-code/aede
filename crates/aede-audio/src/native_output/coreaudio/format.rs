//! HAL integer-format admission, separate from device I/O and source bits.
use crate::dop::{Carrier, Format};

pub(super) const SIGNED: u32 = 4;
pub(super) const PACKED: u32 = 8;
pub(super) const HIGH: u32 = 16;
pub(super) const NON_MIXABLE: u32 = 64;

/// Apple AudioStreamBasicDescription (CoreAudioBaseTypes.h).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Description {
    pub rate: f64,
    pub id: u32,
    pub flags: u32,
    pub bytes_per_packet: u32,
    pub frames_per_packet: u32,
    pub bytes_per_frame: u32,
    pub channels: u32,
    pub bits: u32,
    pub reserved: u32,
}

/// Apple AudioStreamRangedDescription and AudioValueRange, same SDK header.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Ranged {
    pub format: Description,
    pub minimum: f64,
    pub maximum: f64,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Plan {
    pub physical: Description,
    pub virtual_format: Description,
    pub encoding: Encoding,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Encoding {
    Dop(Carrier),
    #[cfg(feature = "integer-output")]
    Pcm(crate::exact_output::ExactPcmAdapter),
}
#[derive(Clone, Copy)]
pub(super) enum Target {
    Dop(Format),
    #[cfg(feature = "integer-output")]
    Pcm(crate::format::IntegerPcmFormat),
}
#[cfg(target_os = "macos")]
impl Target {
    pub fn is_pcm(self) -> bool {
        match self {
            Self::Dop(_) => false,
            #[cfg(feature = "integer-output")]
            Self::Pcm(_) => true,
        }
    }
    pub fn rate(self) -> u32 {
        match self {
            Self::Dop(f) => f.carrier_rate(),
            #[cfg(feature = "integer-output")]
            Self::Pcm(f) => f.sample_rate(),
        }
    }
    pub fn channels(self) -> usize {
        match self {
            Self::Dop(f) => f.channels(),
            #[cfg(feature = "integer-output")]
            Self::Pcm(f) => usize::from(f.channels()),
        }
    }
}
pub(super) fn select(
    physical: &[Ranged],
    virtual_formats: &[Ranged],
    target: Target,
) -> Result<Plan, String> {
    match target {
        Target::Dop(f) => plan(physical, virtual_formats, f),
        #[cfg(feature = "integer-output")]
        Target::Pcm(f) => pcm_plan(physical, virtual_formats, f),
    }
}
#[cfg(feature = "integer-output")]
fn pcm_adapter(
    d: Description,
    source: crate::format::IntegerPcmFormat,
    virtual_format: bool,
) -> Result<crate::exact_output::ExactPcmAdapter, String> {
    use crate::exact_output::{ExactOutputFormat, ExactPcmAdapter, ExactSampleRepresentation as R};
    if d.id != u32::from_be_bytes(*b"lpcm")
        || d.rate != f64::from(source.sample_rate())
        || !(u32::from(source.channels())..=8).contains(&d.channels)
        || d.reserved != 0
        || d.frames_per_packet != 1
        || d.bytes_per_packet != d.bytes_per_frame
        || d.flags & SIGNED == 0
        || d.flags & !(SIGNED | PACKED | HIGH | NON_MIXABLE) != 0
        || (virtual_format && d.flags & NON_MIXABLE == 0)
    {
        return Err("exclusive PCM needs matching signed integer HAL frames".into());
    }
    let representation = match (
        d.bits,
        d.bytes_per_frame / d.channels,
        d.flags & (PACKED | HIGH),
    ) {
        (16, 2, PACKED) => R::Signed16Le,
        (24, 3, PACKED) => R::PackedSigned24Le,
        (24, 4, HIGH) => R::Signed32Le,
        (32, 4, PACKED) => R::Signed32Le,
        _ => return Err("unsupported exact integer HAL representation".into()),
    };
    if d.bytes_per_frame != representation.bytes_per_sample() as u32 * d.channels {
        return Err("inconsistent PCM HAL frame size".into());
    }
    ExactPcmAdapter::new(
        source,
        ExactOutputFormat::new(
            source.sample_rate(),
            source.layout(),
            representation,
            Some(d.bits),
        )
        .map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())
}
#[cfg(feature = "integer-output")]
fn pcm_plan(
    physical: &[Ranged],
    virtual_formats: &[Ranged],
    source: crate::format::IntegerPcmFormat,
) -> Result<Plan, String> {
    // USB drivers can require selecting their exclusive physical variant before
    // accepting the matching integer virtual format. Prefer it when advertised.
    let ordered = physical
        .iter()
        .filter(|p| p.format.flags & NON_MIXABLE != 0)
        .chain(
            physical
                .iter()
                .filter(|p| p.format.flags & NON_MIXABLE == 0),
        );
    for p in ordered {
        let Some(p) = at_pcm_rate(*p, source.sample_rate()) else {
            continue;
        };
        let Ok(physical_adapter) = pcm_adapter(p, source, false) else {
            continue;
        };
        for v in virtual_formats {
            let Some(v) = at_pcm_rate(*v, source.sample_rate()) else {
                continue;
            };
            let Ok(adapter) = pcm_adapter(v, source, true) else {
                continue;
            };
            if p.channels == v.channels
                && adapter.output_format() == physical_adapter.output_format()
            {
                return Ok(Plan {
                    physical: p,
                    virtual_format: v,
                    encoding: Encoding::Pcm(adapter),
                });
            }
        }
    }
    Err("no exclusive integer HAL format preserves source rate, precision and channels".into())
}
#[cfg(feature = "integer-output")]
fn at_pcm_rate(mut r: Ranged, rate: u32) -> Option<Description> {
    let rate = f64::from(rate);
    if !r.minimum.is_finite()
        || !r.maximum.is_finite()
        || r.minimum <= 0.
        || r.minimum > r.maximum
        || rate < r.minimum
        || rate > r.maximum
    {
        return None;
    }
    r.format.rate = rate;
    Some(r.format)
}

pub(super) fn carrier(
    format: Description,
    target: Format,
    virtual_format: bool,
) -> Result<Carrier, String> {
    let allowed = SIGNED | PACKED | HIGH | NON_MIXABLE;
    if format.id != u32::from_be_bytes(*b"lpcm")
        || format.rate != f64::from(target.carrier_rate())
        || format.channels as usize != target.channels()
        || format.bits != 24
        || format.reserved != 0
        || format.frames_per_packet != 1
        || format.bytes_per_packet != format.bytes_per_frame
        || format.flags & SIGNED == 0
        || format.flags & !allowed != 0
        || (virtual_format && format.flags & NON_MIXABLE == 0)
    {
        return Err(
            "DoP needs exact-rate, non-mixable interleaved signed 24-bit integer HAL I/O".into(),
        );
    }
    let bytes = format.bytes_per_frame / format.channels;
    if !format.bytes_per_frame.is_multiple_of(format.channels) {
        return Err("DoP HAL frame width is inconsistent".into());
    }
    match bytes {
        3 if format.flags & HIGH == 0 => Ok(Carrier::Packed24Le),
        4 if format.flags & PACKED == 0 && format.flags & HIGH != 0 => Ok(Carrier::High24In32Le),
        4 if format.flags & (PACKED | HIGH) == 0 => Ok(Carrier::Low24In32Le),
        _ => Err("DoP HAL integer storage is unsupported".into()),
    }
}

pub(super) fn plan(
    physical: &[Ranged],
    virtual_formats: &[Ranged],
    target: Format,
) -> Result<Plan, String> {
    for physical in physical {
        let Some(physical) = at_rate(*physical, target) else {
            continue;
        };
        let Ok(encoding) = carrier(physical, target, false) else {
            continue;
        };
        for virtual_format in virtual_formats {
            let Some(virtual_format) = at_rate(*virtual_format, target) else {
                continue;
            };
            if carrier(virtual_format, target, true).ok() == Some(encoding) {
                return Ok(Plan {
                    physical,
                    virtual_format,
                    encoding: Encoding::Dop(encoding),
                });
            }
        }
    }
    Err("the selected DAC has no matching exclusive integer DoP carrier; no PCM fallback is performed".into())
}

fn at_rate(mut range: Ranged, target: Format) -> Option<Description> {
    let rate = f64::from(target.carrier_rate());
    if !range.minimum.is_finite()
        || !range.maximum.is_finite()
        || range.minimum <= 0.0
        || range.minimum > range.maximum
        || rate < range.minimum
        || rate > range.maximum
    {
        return None;
    }
    range.format.rate = rate;
    Some(range.format)
}

#[cfg(test)]
#[path = "format_tests.rs"]
mod tests;
