//! Preserve the complete source entry while filtering the catalogue projection.
use super::{FileAnalysis, Json};

impl FileAnalysis {
    // Older stores projected placeholder zeroes and false flags as measured values.
    // Apply the same rule on reload as on import, including for future check names.
    pub(crate) fn with_coverage(mut self) -> Result<Self, &'static str> {
        if self.source != "flaccompagnon" {
            return Ok(self);
        }
        let names = match self
            .source_data
            .as_ref()
            .and_then(|row| row.get("analyses_run"))
        {
            None | Some(Json::Null) => return Ok(self),
            Some(Json::Arr(names))
                if names.len() <= 64
                    && names
                        .iter()
                        .all(|v| v.as_str().is_some_and(|s| s.len() <= 64)) =>
            {
                names
            }
            _ => return Err("analyses_run must be a list of check names"),
        };
        let ran = |key| names.iter().any(|name| name.as_str() == Some(key));
        if !ran("authenticity") {
            self.summary = None;
            self.detail = None;
            self.transcoding = None;
            self.upscaling = None;
            self.upsampling = None;
        }
        if !ran("clipping") {
            self.clipped = None;
            self.clipped_samples = None;
            self.clip_events = None;
            self.peak_dbfs = None;
            self.true_peak_dbtp = None;
        }
        if !ran("bit-depth") {
            self.real_bit_depth = None;
            self.requant_rate = None;
        }
        if !ran("spectrum") {
            self.cutoff_hz = None;
            self.cutoff_ratio = None;
        }
        if !ran("stereo") {
            self.fake_stereo = None;
        }
        if !ran("loudness") {
            self.integrated_lufs = None;
        }
        if !ran("dynamics") {
            self.dr_db = None;
        }
        if !ran("flac-md5") {
            self.md5_state = None;
            self.md5_detail = None;
        }
        if !ran("fingerprints") {
            self.file_md5 = None;
        }
        Ok(self)
    }
}
