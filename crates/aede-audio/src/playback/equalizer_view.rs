//! Device-free editor projection; the renderer never designs or evaluates filters.
use super::{PlaybackProfile, equalizer_json};
use crate::dsp::equalizer::{
    FREQUENCY_HZ_LIMITS, FilterKind, GAIN_DB_LIMITS, MAX_BANDS, Mode, Q_LIMITS,
};
use serde_json::{Value, json};
impl PlaybackProfile {
    /// Inspect retained controls and analytical response for an explicitly stated PCM clock.
    /// The grid contains 256 logarithmic frequencies; processing still validates the real clock.
    /// `rebase_edits` advertises baseline/draft application; its absence in older clients keeps explicit Apply.
    pub fn equalizer_view(&self, sample_rate: u32) -> Result<Value, String> {
        self.validate()?;
        let equalizer = &self.effects.equalizer;
        let response = equalizer
            .frequency_response(sample_rate, 256)
            .map_err(|e| e.to_string())?;
        let channels=(0..2).map(|i|json!({"graphic_key":match equalizer.channel_settings(i).mode {crate::dsp::equalizer::Mode::Parametric=>None,crate::dsp::equalizer::Mode::Graphic10=>Some("octave"),crate::dsp::equalizer::Mode::Graphic15=>Some("two_thirds"),crate::dsp::equalizer::Mode::Graphic31=>Some("third")},"bands":equalizer.bands_for_channel(i).iter().map(equalizer_json::band_value).collect::<Vec<_>>(),"sum_db":response.channels[i].sum_db,"bands_db":response.channels[i].bands_db})).collect::<Vec<_>>();
        let handles=(0..2).map(|channel| {
            let curve=equalizer.curve_handles(sample_rate,channel)?;
            equalizer.point_handles(sample_rate,channel).map(|points|points.iter().zip(curve).map(|(p,c)|json!({"band":p.band,"x":p.x,"y":p.y,"curve_y":c.y,"move_x":p.move_x,"move_y":p.move_y,"adjust_q":p.adjust_q,"clipped":p.clipped,"q_left":p.q_left,"q_right":p.q_right})).collect::<Vec<_>>())
        }).collect::<Result<Vec<_>,crate::dsp::equalizer::Error>>().map_err(|e|e.to_string())?;
        Ok(
            json!({"rebase_edits":true,"band_actions":true,"room_corrections":super::room_json::view(self),"source_channels":super::pre_json::view(self.pre_downmix.as_deref())?,"room":super::room_json::controls(),"effects":self.effects_view(sample_rate)?,"editor_version":1,"max_import_bytes":super::MAX_AUTOEQ_BYTES,"has_impulse":self.effects.impulse.is_some(),"preamp_db":self.preamp,"corrections":super::correction_json::value(self),"handles":handles,"version":1,"equalizer":equalizer_json::value(equalizer),"modes":Mode::ALL.map(Mode::as_str),"gain_kinds":FilterKind::ALL.into_iter().filter(|k|k.has_gain()).map(FilterKind::as_str).collect::<Vec<_>>(),"kinds":FilterKind::ALL.map(FilterKind::as_str),"default_band":equalizer_json::band_value(&Default::default()),"limits":{"preamp_db":super::PREAMP_DB_LIMITS,"frequency_hz":FREQUENCY_HZ_LIMITS,"gain_db":GAIN_DB_LIMITS,"q":Q_LIMITS,"band_count":[1,MAX_BANDS]},"response":{"sample_rate":sample_rate,"frequencies_hz":response.frequencies_hz,"channels":channels}}),
        )
    }
}
#[cfg(test)]
#[path = "equalizer_view_tests.rs"]
mod tests;
