//! DSP presentation and telemetry contract shared by every native/CLI adapter.
use super::PlaybackProfile;
use crate::dsp::effects::{self, CrossfeedConfig, DspDiagnostics};
use serde_json::{Value, json};
impl PlaybackProfile {
    pub(super) fn effects_view(&self, rate: u32) -> Result<Value, String> {
        let bound = self.effects.filter_bound(rate).map_err(|e| e.to_string())?;
        let config = self.effects.crossfeed_config;
        let impulse = self
            .effects
            .impulse
            .as_ref()
            .map(|ir| ir.inspect(rate))
            .transpose()
            .map_err(|e| e.to_string())?;
        let impulse=impulse.map(|ir|json!({"source_rate":ir.source_rate,"source_channels":ir.source_channels,"source_frames":ir.source_frames,"output_rate":ir.output_rate,"output_frames":ir.output_frames,"adaptation_delay_ms":ir.adaptation_delay_ms,"leading_silence_frames":ir.leading_silence_frames,"dominant_tap_frames":ir.dominant_tap_frames,"peak_bound":ir.peak_bound,"envelope":ir.envelope,"frequencies_hz":ir.frequencies_hz,"magnitude_db":ir.magnitude_db}));
        let latency = self
            .effects
            .ceiling_db
            .map(|db| effects::Limiter::new(rate, db).map(|l| l.latency_frames()))
            .transpose()
            .map_err(|e| e.to_string())?
            .unwrap_or(0);
        Ok(
            json!({"version":1,"equalizer_compensation":self.effects.equalizer_compensation,"equalizer_compensation_db":self.effects.equalizer_compensation_db(rate).map_err(|e|e.to_string())?,"sample_rate":rate,"crossfeed":self.effects.crossfeed,"crossfeed_config":super::effects_json::value(config),"direct_attenuation_db":config.direct_attenuation_db(),"high_cutoff_hz":config.high_cutoff_hz(),"crossfeed_preset_id":CrossfeedConfig::PRESETS.iter().find(|(_, c)| *c == config).map(|(id,_)|*id),"crossfeed_presets":CrossfeedConfig::PRESETS.map(|(id,c)|json!({"id":id,"config":super::effects_json::value(c)})),"limits":{"cutoff_hz":effects::CUTOFF_HZ_LIMITS,"feed_db":effects::FEED_DB_LIMITS,"direct_db":effects::DIRECT_DB_LIMITS,"strength":[0,1],"delay_us":effects::DELAY_US_LIMITS},"slopes_db_oct":effects::SLOPES_DB_OCT,"true_peak":self.effects.ceiling_db.is_some(),"ceiling_db":self.effects.ceiling_db.unwrap_or(-1.),"ceiling_db_limits":[-24,-0.1],"limiter_latency_frames":latency,"limiter_latency_ms":1000.*latency as f64/f64::from(rate),"reserve_db":if self.effects.ceiling_db.is_some(){effects::RESERVE_DB}else{0.},"filter_bound_db":20.*bound.log10(),"target_lufs":self.render.target_lufs,"normalize":self.normalize.as_str(),"normalization_modes":["off","track","album"],"render":super::render_json::value(self.render),"render_limits":{"target_lufs":super::TARGET_LUFS_LIMITS,"output_rates":super::OUTPUT_RATES,"quality":crate::dsp::ResamplingQuality::ALL.map(|q|q.as_str()),"buffer_ms":super::BUFFER_MS_LIMITS},"impulse":impulse}),
        )
    }
}
/// Generated PCM diagnostics, never a measurement of the DAC or of device-consumed samples.
/// A missing dB value denotes digital silence, not zero dBFS.
pub fn diagnostics_json(d: &DspDiagnostics) -> Value {
    let db = |v: f32| if v > 0. { Some(20. * v.log10()) } else { None };
    let finite = |v: f32| v.is_finite().then_some(v);
    json!({"version":1,"stage":"produced_pcm","output_channels": d.output_channels, "sample_rate":d.sample_rate,"input_frames":d.input_frames,"output_frames":d.output_frames,"input_rms_dbfs":d.input_rms.map(db),"output_rms_dbfs":d.output_rms.map(db),"input_peak_dbfs":d.input_peak.map(db),"output_peak_dbfs":d.output_peak.map(db),"volume_db":db(d.volume),"source_gain_db":d.source_gain_db,"preventive_headroom_db":d.preventive_headroom_db,"measured_peak":d.measured_peak,"filter_transition_frames":d.filter_transition_frames,"live_filter_headroom_db":d.live_filter_headroom_db,"guarded_samples":d.guarded_samples,"limiter_latency_frames":d.limiter_latency_frames,"convolution_quantum_frames":d.convolution_quantum_frames,"convolution_tail_frames":d.convolution_tail_frames,"crossfeed_tail_frames":d.crossfeed_tail_frames,"equalizer_compensation_db":d.equalizer_compensation_db,"limiter":d.limiter.map(|p|json!({"reduction_db":p.reduction_db,"maximum_reduction_db":p.maximum_reduction_db,"input_peak_dbtp":finite(p.input_peak_dbtp),"output_peak_dbtp":finite(p.output_peak_dbtp)}))})
}
