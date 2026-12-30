//! Bounded validation before artwork is published.
//!
//! The codecs decode pixels; the container guards require a complete, single
//! image and bound their work before allocation. JPEG has no integrity checksum:
//! a changed stream that remains decodable, including some streams repaired
//! with an early EOI marker, cannot be certified as the original image.

use std::io::{self, BufRead, Cursor, Read, Seek, SeekFrom};
use std::time::{Duration, Instant};

/// Maximum accepted encoded image length.
pub const MAX_BYTES: usize = 32 * 1024 * 1024;
const MAX_AXIS: usize = 8192;
const MAX_PIXELS: usize = 16_000_000;
const MAX_OUTPUT: usize = 128 * 1024 * 1024;
const MAX_PARTS: usize = 16_384;
const MAX_SCANS: usize = 64;
const TIME_BUDGET: Duration = Duration::from_secs(5);

#[path = "image_render.rs"]
mod rendering;
pub use rendering::{inspect, render};

/// Validates all image rows before any filesystem mutation.
///
/// PNG checks include every chunk CRC, IDAT Adler-32 and the final IEND.
/// Animated PNG is refused rather than validating only its default frame.
/// JPEG uses the codec's strict mode and requires the final EOI. Input size,
/// dimensions, pixel count and scan/chunk counts bound the work. PNG's internal
/// allocation limit is best effort; the output budget is not a total RSS cap.
/// The deadline is cooperative at reads and PNG rows, with a final check before
/// publication; it cannot interrupt a codec's computation between those points.
pub fn validate(bytes: &[u8], format: &str) -> Result<(), String> {
    validate_with_budget(bytes, format, TIME_BUDGET)
}

fn validate_with_budget(bytes: &[u8], format: &str, budget: Duration) -> Result<(), String> {
    let started = Instant::now();
    let elapsed = || started.elapsed();
    validate_with_deadline(bytes, format, &TimeBudget::new(&elapsed, budget))
}

fn validate_with_deadline(
    bytes: &[u8],
    format: &str,
    budget: &TimeBudget<'_>,
) -> Result<(), String> {
    if bytes.len() > MAX_BYTES {
        return Err("image exceeds the 32 MiB download limit".into());
    }
    budget.check()?;
    match format {
        "jpg" => validate_jpeg(bytes, budget)?,
        "png" => validate_png(bytes, budget)?,
        _ => return Err("unsupported image format".into()),
    }
    budget.check()
}

/// One cooperative deadline for validation, decoding and response rendering.
/// Production uses Instant; an injected clock keeps pixel tests independent of
/// CPU scheduling while exercising the same deadline checks deterministically.
struct TimeBudget<'a> {
    elapsed: &'a dyn Fn() -> Duration,
    limit: Duration,
}

impl<'a> TimeBudget<'a> {
    fn new(elapsed: &'a dyn Fn() -> Duration, limit: Duration) -> Self {
        Self { elapsed, limit }
    }

    fn check(&self) -> Result<(), String> {
        if (self.elapsed)() >= self.limit {
            Err("image validation exceeded its time budget".into())
        } else {
            Ok(())
        }
    }
}

/// A host may attach advice about requesting a smaller image to this diagnostic.
pub const DIMENSION_LIMIT_ERROR: &str =
    "image exceeds the limits of 8192 pixels per axis and 16 million pixels";

/// Check raster dimensions before allocating or decoding samples.
pub fn dimensions(width: usize, height: usize) -> Result<(), String> {
    if width == 0
        || height == 0
        || width > MAX_AXIS
        || height > MAX_AXIS
        || width.checked_mul(height).is_none_or(|n| n > MAX_PIXELS)
    {
        Err(DIMENSION_LIMIT_ERROR.into())
    } else {
        Ok(())
    }
}

fn png_container(bytes: &[u8], budget: &TimeBudget<'_>) -> Result<(), String> {
    let mut at = 8;
    for part in 0..MAX_PARTS {
        budget.check()?;
        let header = bytes.get(at..at + 8).ok_or("truncated PNG chunk")?;
        let length = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as usize;
        let end = at
            .checked_add(12)
            .and_then(|at| at.checked_add(length))
            .filter(|end| *end <= bytes.len())
            .ok_or("truncated PNG chunk")?;
        let kind = &header[4..8];
        if part == 0 {
            if kind != b"IHDR" || length != 13 {
                return Err("PNG must begin with an IHDR chunk".into());
            }
            let data = &bytes[at + 8..end - 4];
            let width = u32::from_be_bytes([data[0], data[1], data[2], data[3]]) as usize;
            let height = u32::from_be_bytes([data[4], data[5], data[6], data[7]]) as usize;
            dimensions(width, height)?;
        }
        if matches!(kind, b"acTL" | b"fcTL" | b"fdAT") {
            return Err("animated PNG artwork is not supported".into());
        }
        if kind == b"IEND" {
            return if length == 0 && end == bytes.len() {
                Ok(())
            } else {
                Err("invalid PNG end or data after IEND".into())
            };
        }
        at = end;
    }
    Err("PNG exceeds the chunk-count limit".into())
}

fn validate_png(bytes: &[u8], budget: &TimeBudget<'_>) -> Result<(), String> {
    png_container(bytes, budget)?;
    let mut options = png::DecodeOptions::default();
    options.set_ignore_checksums(false);
    options.set_skip_ancillary_crc_failures(false);
    let mut decoder = png::Decoder::new_with_options(TimedCursor::new(bytes, budget), options);
    decoder.set_limits(png::Limits {
        bytes: 16 * 1024 * 1024,
    });
    // Compressed ancillary metadata is not needed for pixel validation and
    // must not turn a small picture into an unbounded metadata expansion.
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    let mut reader = decoder
        .read_info()
        .map_err(|e| format!("invalid PNG: {e}"))?;
    let output = reader
        .output_buffer_size()
        .ok_or("PNG output size overflow")?;
    if output > MAX_OUTPUT {
        return Err("PNG exceeds the decoded-output budget".into());
    }
    if reader.info().color_type == png::ColorType::Indexed {
        let info = reader.info();
        let width = info.width as usize;
        let depth = info.bit_depth as usize;
        let palette_bytes = info.palette.as_ref().map_or(0, |p| p.len());
        let entries = palette_bytes / 3;
        if !matches!(depth, 1 | 2 | 4 | 8)
            || palette_bytes % 3 != 0
            || entries == 0
            || entries > (1 << depth)
        {
            return Err("invalid PNG palette size".into());
        }
        if info
            .trns
            .as_ref()
            .is_some_and(|alpha| alpha.len() > entries)
        {
            return Err("PNG transparency exceeds its palette".into());
        }
        // EXPAND fills missing palette entries with black. Validate the raw
        // indices instead, after the codec has reassembled any Adam7 passes.
        let mut indices = Vec::new();
        indices
            .try_reserve_exact(output)
            .map_err(|_| "cannot allocate PNG validation buffer")?;
        indices.resize(output, 0);
        reader
            .next_frame(&mut indices)
            .map_err(|e| format!("invalid PNG: {e}"))?;
        let row_bytes = (width * depth).div_ceil(8);
        let mask = (1u16 << depth) - 1;
        for row in indices.chunks_exact(row_bytes) {
            budget.check()?;
            for pixel in 0..width {
                let bit = pixel * depth;
                let index = (u16::from(row[bit / 8]) >> (8 - depth - bit % 8)) & mask;
                if usize::from(index) >= entries {
                    return Err("PNG pixel refers to a missing palette entry".into());
                }
            }
        }
    } else {
        while reader
            .next_interlaced_row()
            .map_err(|e| format!("invalid PNG: {e}"))?
            .is_some()
        {
            budget.check()?;
        }
    }
    reader.finish().map_err(|e| format!("invalid PNG: {e}"))
}

fn jpeg_container(bytes: &[u8], budget: &TimeBudget<'_>) -> Result<(), String> {
    if !bytes.starts_with(&[0xff, 0xd8]) {
        return Err("missing JPEG start".into());
    }
    let mut at = 2;
    let mut scans = 0;
    for _ in 0..MAX_PARTS {
        budget.check()?;
        if bytes.get(at) != Some(&0xff) {
            return Err("invalid JPEG marker".into());
        }
        while bytes.get(at) == Some(&0xff) {
            at += 1;
        }
        let marker = *bytes.get(at).ok_or("truncated JPEG marker")?;
        at += 1;
        if marker == 0xd9 {
            return if scans > 0 && at == bytes.len() {
                Ok(())
            } else {
                Err("invalid JPEG end or data after EOI".into())
            };
        }
        if matches!(marker, 0x00 | 0xd8 | 0xd0..=0xd7 | 0x01) {
            return Err("unexpected JPEG marker outside a scan".into());
        }
        let length = bytes.get(at..at + 2).ok_or("truncated JPEG segment")?;
        let length = usize::from(u16::from_be_bytes([length[0], length[1]]));
        let end = at
            .checked_add(length)
            .filter(|end| length >= 2 && *end <= bytes.len())
            .ok_or("truncated JPEG segment")?;
        if matches!(marker, 0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf) {
            let frame = bytes
                .get(at + 2..end)
                .filter(|f| f.len() >= 6)
                .ok_or("truncated JPEG frame")?;
            let height = usize::from(u16::from_be_bytes([frame[1], frame[2]]));
            let width = usize::from(u16::from_be_bytes([frame[3], frame[4]]));
            dimensions(width, height)?;
            let components = usize::from(frame[5]);
            if !matches!(components, 1 | 3 | 4) || frame.len() != 6 + components * 3 {
                return Err("invalid JPEG component count".into());
            }
            let mut blocks = 0;
            for component in frame[6..].as_chunks::<3>().0 {
                let h = component[1] >> 4;
                let v = component[1] & 15;
                if !(1..=4).contains(&h) || !(1..=4).contains(&v) {
                    return Err("invalid JPEG sampling factors".into());
                }
                blocks += usize::from(h) * usize::from(v);
            }
            if blocks > 10 {
                return Err("JPEG exceeds the sampling-block limit".into());
            }
        }
        at = end;
        if marker == 0xda {
            scans += 1;
            if scans > MAX_SCANS {
                return Err("JPEG exceeds the 64-scan limit".into());
            }
            // This only locates entropy boundaries; the codec validates Huffman
            // data and reconstructs pixels. FF00 is stuffing, FFD0..D7 restart.
            loop {
                budget.check()?;
                let offset = bytes
                    .get(at..)
                    .and_then(|b| b.iter().position(|b| *b == 0xff))
                    .ok_or("JPEG is missing its final EOI marker")?;
                at += offset;
                let mut next = at + 1;
                while bytes.get(next) == Some(&0xff) {
                    next += 1;
                }
                match bytes.get(next) {
                    Some(0x00 | 0xd0..=0xd7) => at = next + 1,
                    Some(_) => break,
                    None => return Err("truncated JPEG entropy data".into()),
                }
            }
        }
    }
    Err("JPEG exceeds the marker-count limit".into())
}

fn validate_jpeg(bytes: &[u8], budget: &TimeBudget<'_>) -> Result<(), String> {
    use zune_jpeg::zune_core::options::DecoderOptions;
    jpeg_container(bytes, budget)?;
    let options = DecoderOptions::default()
        .set_strict_mode(true)
        .set_use_unsafe(false)
        .set_max_width(MAX_AXIS)
        .set_max_height(MAX_AXIS)
        .jpeg_set_max_scans(MAX_SCANS);
    let mut decoder =
        zune_jpeg::JpegDecoder::new_with_options(TimedCursor::new(bytes, budget), options);
    decoder
        .decode_headers()
        .map_err(|e| format!("invalid JPEG: {e}"))?;
    let size = decoder
        .output_buffer_size()
        .filter(|n| *n <= MAX_OUTPUT)
        .ok_or("JPEG exceeds the decoded-output budget")?;
    let mut output = Vec::new();
    output
        .try_reserve_exact(size)
        .map_err(|_| "cannot allocate JPEG validation buffer")?;
    output.resize(size, 0);
    decoder
        .decode_into(&mut output)
        .map_err(|e| format!("invalid JPEG: {e}"))
}

struct TimedCursor<'bytes, 'budget> {
    cursor: Cursor<&'bytes [u8]>,
    budget: &'budget TimeBudget<'budget>,
}

impl<'bytes, 'budget> TimedCursor<'bytes, 'budget> {
    fn new(bytes: &'bytes [u8], budget: &'budget TimeBudget<'budget>) -> Self {
        Self {
            cursor: Cursor::new(bytes),
            budget,
        }
    }
    fn check(&self) -> io::Result<()> {
        self.budget
            .check()
            .map_err(|e| io::Error::new(io::ErrorKind::TimedOut, e))
    }
}

impl Read for TimedCursor<'_, '_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.check()?;
        self.cursor.read(buffer)
    }
}

impl BufRead for TimedCursor<'_, '_> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        self.check()?;
        self.cursor.fill_buf()
    }
    fn consume(&mut self, amount: usize) {
        self.cursor.consume(amount);
    }
}

impl Seek for TimedCursor<'_, '_> {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.check()?;
        self.cursor.seek(position)
    }
}

#[cfg(test)]
#[path = "image_test_support.rs"]
mod test_support;

#[cfg(test)]
#[path = "image_tests.rs"]
mod tests;

/// Recognise a container signature only. Use [validated_format] before publication.
pub fn image_kind(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        // JPEG: SOI marker, then the start of the first segment.
        [0xFF, 0xD8, 0xFF, ..] => Some("jpg"),
        [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, ..] => Some("png"),
        _ => None,
    }
}

/// A validated original or a derived PNG thumbnail kept only in memory.
///
/// Rendering never changes the source bytes or writes a file. Thumbnails keep
/// the aspect ratio, never enlarge the original and retain PNG sample depth.
#[derive(Debug)]
pub struct RenderedImage {
    /// Original JPEG/PNG bytes, or a losslessly encoded PNG thumbnail.
    pub bytes: Vec<u8>,
    /// Validated container, either `jpg` or `png`.
    pub format: &'static str,
}

/// Number within one kind in source order. The first index is zero.
pub fn positions<Kind: Copy + Eq + std::hash::Hash>(kinds: &[Kind]) -> Vec<(usize, usize)> {
    let mut totals = std::collections::HashMap::<Kind, usize>::new();
    for kind in kinds {
        *totals.entry(*kind).or_default() += 1;
    }
    let mut seen = std::collections::HashMap::<Kind, usize>::new();
    let mut out = Vec::with_capacity(kinds.len());
    for kind in kinds {
        let index = seen.entry(*kind).or_default();
        out.push((*index, totals.get(kind).copied().unwrap_or_default()));
        *index += 1;
    }
    out
}

/// Subfolder reserved for non-cover artwork.
pub const EXTRAS: &str = "artwork";

/// Companion directory for non-cover images.
pub fn extras_in(folder: &std::path::Path) -> std::path::PathBuf {
    folder.join(EXTRAS)
}

/// Name a trusted stem and extension. Multiple images of a kind start at 01.
pub fn image_name(stem: &str, format: &str, index: usize, of: usize) -> String {
    if of <= 1 {
        format!("{stem}.{format}")
    } else {
        format!("{stem}-{:02}.{format}", index.saturating_add(1))
    }
}

/// Determine the extension from the bytes and check the complete image.
pub fn validated_format(bytes: &[u8]) -> Result<&'static str, String> {
    let format = image_kind(bytes).ok_or_else(|| {
        format!(
            "what came back is not a JPEG or a PNG ({} bytes)",
            bytes.len()
        )
    })?;
    validate(bytes, format)?;
    Ok(format)
}

/// Encode packed 8-bit grayscale or RGB samples, with no row padding.
pub fn encode_png(
    width: usize,
    height: usize,
    samples: &[u8],
    rgb: bool,
) -> Result<Vec<u8>, String> {
    dimensions(width, height)?;
    let color = if rgb {
        png::ColorType::Rgb
    } else {
        png::ColorType::Grayscale
    };
    if samples.len() != width * height * color.samples() {
        return Err("wrong number of image samples".into());
    }
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, width as u32, height as u32);
        encoder.set_color(color);
        let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
        writer
            .write_image_data(samples)
            .map_err(|e| e.to_string())?;
        writer.finish().map_err(|e| e.to_string())?;
    }
    if bytes.len() > MAX_BYTES {
        return Err("encoded PNG exceeds 32 MiB".into());
    }
    Ok(bytes)
}
