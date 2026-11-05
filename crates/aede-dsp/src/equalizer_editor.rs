//! Shared parameter-space handles and edits, independent of pixels and input devices.
use super::{Band, EqualizerProfile, Error, FREQUENCY_HZ_LIMITS, GAIN_DB_LIMITS, Mode, Q_LIMITS};
/// A parameter handle on a logarithmic 10 Hz–20 kHz (or admitted Nyquist) display.
#[derive(Clone, Copy, Debug)]
pub struct PointHandle {
    /// Slot index in the selected layout.
    pub band: usize,
    /// Normalized horizontal position (clipped for off-display retained frequencies).
    pub x: f64,
    /// Normalized vertical position, zero at +24 dB, one at −24 dB.
    pub y: f64,
    /// Frequency is editable only in parametric layouts.
    pub move_x: bool,
    /// Gain is editable only for gain-bearing shapes.
    pub move_y: bool,
    /// Q is editable only in parametric layouts.
    pub adjust_q: bool,
    /// Whether its frequency lies outside the displayed grid.
    pub clipped: bool,
    /// Normalized Q width endpoints; absent outside the display or in graphic mode.
    pub q_left: Option<f64>,
    pub q_right: Option<f64>,
}
/// Device-independent keyboard directions.
#[derive(Clone, Copy, Debug)]
pub enum PointDirection {
    /// Lower frequency.
    Left,
    /// Higher frequency.
    Right,
    /// Raise gain or Q.
    Up,
    /// Lower gain or Q.
    Down,
}
/// A complete absolute pointer position, or one relative keyboard edit.
#[derive(Clone, Copy, Debug)]
pub enum PointEdit {
    /// Only supported axes may be supplied. Finite coordinates outside the plot are clamped.
    Position {
        /// Log-frequency coordinate.
        x: Option<f64>,
        /// Gain coordinate.
        y: Option<f64>,
    },
    /// Drag one Q width endpoint without changing centre or gain.
    Width {
        /// Normalized log-frequency endpoint.
        x: f64,
        /// Select the upper endpoint, otherwise the lower endpoint.
        right: bool,
    },
    /// Semitone frequency/Q steps (one tenth when fine); gain steps 0.5/0.1 dB.
    Key {
        /// Requested direction.
        direction: PointDirection,
        /// Smaller increments.
        fine: bool,
        /// Adjust Q instead of gain.
        adjust_q: bool,
    },
}
fn handle(rate: u32, index: usize, band: Band, mode: Mode) -> Result<PointHandle, Error> {
    let raw_x = (f64::from(band.frequency_hz) / 10.).ln()
        / (super::curve::display_upper_hz(rate)? / 10.).ln();
    let span = (super::curve::display_upper_hz(rate)? / 10.).ln();
    let width = (1. / (2. * f64::from(band.q))).asinh() / span;
    let endpoint = |x: f64| {
        (mode == Mode::Parametric && (0. ..=1.).contains(&raw_x) && (0. ..=1.).contains(&x))
            .then_some(x)
    };
    Ok(PointHandle {
        band: index,
        x: raw_x.clamp(0., 1.),
        y: (GAIN_DB_LIMITS[1] - f64::from(band.gain_db)) / (GAIN_DB_LIMITS[1] - GAIN_DB_LIMITS[0]),
        move_x: mode == Mode::Parametric,
        move_y: band.kind.has_gain(),
        adjust_q: mode == Mode::Parametric,
        clipped: !(0. ..=1.).contains(&raw_x),
        q_left: endpoint(raw_x - width),
        q_right: endpoint(raw_x + width),
    })
}
impl EqualizerProfile {
    /// Return handles for retained selected controls, including bypassed slots.
    pub fn point_handles(&self, rate: u32, channel: usize) -> Result<Vec<PointHandle>, Error> {
        self.validate()?;
        super::curve::display_upper_hz(rate)?;
        if channel > 1 {
            return Err(Error::InvalidProfile);
        }
        let mode = self.channel_settings(channel).mode;
        self.bands_for_channel(channel)
            .into_iter()
            .enumerate()
            .map(|(i, b)| handle(rate, i, b, mode))
            .collect()
    }
    /// Place vector-style handles on the actual summed filter response, including bypass.
    pub fn curve_handles(&self, rate: u32, channel: usize) -> Result<Vec<PointHandle>, Error> {
        let mut handles = self.point_handles(rate, channel)?;
        if !self.enabled {
            for h in &mut handles {
                h.y = 0.5;
            }
            return Ok(handles);
        }
        let bands = self.bands_for_channel(channel);
        for h in &mut handles {
            let frequency = 10. * (super::curve::display_upper_hz(rate)? / 10.).powf(h.x);
            let gain = bands.iter().try_fold(0., |sum, band| {
                super::curve::band_db(*band, rate, frequency).map(|value| sum + value)
            })?;
            h.y = ((24. - gain) / 48.).clamp(0., 1.);
        }
        Ok(handles)
    }
    /// Edit an aggregate response point. Bell/shelf centre gains share the streaming coefficients.
    /// A direct curve gesture explicitly activates the master and selected band.
    pub fn edit_curve_point(
        &self,
        rate: u32,
        channel: usize,
        index: usize,
        edit: PointEdit,
    ) -> Result<Self, Error> {
        self.validate()?;
        let mut next = self.clone();
        next.enabled = true;
        let target = if channel == 0 {
            &mut next
        } else {
            next.right.as_deref_mut().ok_or(Error::InvalidProfile)?
        };
        if target.mode == Mode::Parametric {
            target
                .bands
                .get_mut(index)
                .ok_or(Error::InvalidProfile)?
                .enabled = true;
        }
        if let PointEdit::Position { x, y: Some(y) } = edit {
            if !y.is_finite() {
                return Err(Error::InvalidProfile);
            }
            if let Some(x) = x {
                next = next.edit_point(
                    rate,
                    channel,
                    index,
                    PointEdit::Position {
                        x: Some(x),
                        y: None,
                    },
                )?;
            }
            let bands = next.bands_for_channel(channel);
            let band = *bands.get(index).ok_or(Error::InvalidProfile)?;
            let other = bands
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != index)
                .try_fold(0., |sum, (_, b)| {
                    super::curve::band_db(*b, rate, f64::from(band.frequency_hz)).map(|v| sum + v)
                })?;
            let total = 24. - 48. * y.clamp(0., 1.);
            let factor = if matches!(
                band.kind,
                super::FilterKind::LowShelf | super::FilterKind::HighShelf
            ) {
                2.
            } else {
                1.
            };
            let gain = ((total - other) * factor).clamp(GAIN_DB_LIMITS[0], GAIN_DB_LIMITS[1]);
            next.edit_point(
                rate,
                channel,
                index,
                PointEdit::Position {
                    x: None,
                    y: Some((24. - gain) / 48.),
                },
            )
        } else {
            next.edit_point(rate, channel, index, edit)
        }
    }
    /// Add one bounded parametric curve point, preserving hidden retained settings beyond it.
    pub fn add_curve_point(
        &self,
        rate: u32,
        channel: usize,
        x: f64,
        y: f64,
    ) -> Result<Self, Error> {
        self.validate()?;
        if channel > 1 || (channel == 1 && self.channels_linked) {
            return Err(Error::InvalidProfile);
        }
        let mut next = self.clone();
        let target = if channel == 0 {
            &mut next
        } else {
            next.right.as_deref_mut().ok_or(Error::InvalidProfile)?
        };
        if target.mode != Mode::Parametric || target.band_count >= super::MAX_BANDS {
            return Err(Error::InvalidProfile);
        }
        let index = target.band_count;
        if index == target.bands.len() {
            target.bands.push(Band::default());
        } else {
            target.bands[index] = Band::default();
        }
        target.band_count += 1;
        next.edit_curve_point(
            rate,
            channel,
            index,
            PointEdit::Position {
                x: Some(x),
                y: Some(y),
            },
        )
    }
    /// Remove a selected parametric band, retaining hidden slots and the other channel.
    pub fn remove_curve_point(
        &self,
        rate: u32,
        channel: usize,
        index: usize,
    ) -> Result<Self, Error> {
        self.validate()?;
        if channel > 1 || channel == 1 && self.channels_linked {
            return Err(Error::InvalidProfile);
        }
        let mut next = self.clone();
        let target = if channel == 0 {
            &mut next
        } else {
            next.right.as_deref_mut().ok_or(Error::InvalidProfile)?
        };
        if target.mode != Mode::Parametric || target.band_count <= 1 || index >= target.band_count {
            return Err(Error::InvalidProfile);
        }
        target.bands.remove(index);
        target.band_count -= 1;
        next.peak_bound(rate)?;
        Ok(next)
    }
    /// Edit a captured profile atomically. Linking, fixed graphic centres/Q and Nyquist are
    /// enforced here; renderers supply normalized input, never frequency/gain formulas.
    pub fn edit_point(
        &self,
        rate: u32,
        channel: usize,
        index: usize,
        edit: PointEdit,
    ) -> Result<Self, Error> {
        self.validate()?;
        if channel > 1 || (channel == 1 && self.channels_linked) {
            return Err(Error::InvalidProfile);
        }
        let original = *self
            .bands_for_channel(channel)
            .get(index)
            .ok_or(Error::InvalidProfile)?;
        let h = handle(rate, index, original, self.channel_settings(channel).mode)?;
        let mut frequency = f64::from(original.frequency_hz);
        let mut gain = f64::from(original.gain_db);
        let mut q = f64::from(original.q);
        match edit {
            PointEdit::Position { x, y } => {
                if x.is_none() && y.is_none() {
                    return Err(Error::InvalidProfile);
                }
                if let Some(x) = x {
                    if !h.move_x || !x.is_finite() {
                        return Err(Error::InvalidProfile);
                    }
                    frequency =
                        10. * (super::curve::display_upper_hz(rate)? / 10.).powf(x.clamp(0., 1.));
                }
                if let Some(y) = y {
                    if !h.move_y || !y.is_finite() {
                        return Err(Error::InvalidProfile);
                    }
                    gain = (GAIN_DB_LIMITS[1]
                        - (GAIN_DB_LIMITS[1] - GAIN_DB_LIMITS[0]) * y.clamp(0., 1.))
                    .clamp(GAIN_DB_LIMITS[0], GAIN_DB_LIMITS[1]);
                }
            }
            PointEdit::Width { x, right } => {
                if !h.adjust_q || h.clipped || !x.is_finite() {
                    return Err(Error::InvalidProfile);
                }
                let distance = if right { x - h.x } else { h.x - x };
                let span = (super::curve::display_upper_hz(rate)? / 10.).ln();
                // Clamp before sinh: hostile finite pointer coordinates must not overflow.
                let width = (distance * span).clamp(
                    (1. / (2. * Q_LIMITS[1])).asinh(),
                    (1. / (2. * Q_LIMITS[0])).asinh(),
                );
                q = 1. / (2. * width.sinh());
            }
            PointEdit::Key {
                direction,
                fine,
                adjust_q,
            } => {
                let step = if fine { 120. } else { 12. };
                match direction {
                    PointDirection::Left | PointDirection::Right => {
                        if adjust_q || !h.move_x {
                            return Err(Error::InvalidProfile);
                        }
                        let sign = if matches!(direction, PointDirection::Right) {
                            1.
                        } else {
                            -1.
                        };
                        // The display may clip a valid retained centre. Keyboard edits
                        // follow parameter limits; the actual clock is checked below.
                        frequency = (frequency * 2_f64.powf(sign / step))
                            .clamp(FREQUENCY_HZ_LIMITS[0], FREQUENCY_HZ_LIMITS[1]);
                    }
                    PointDirection::Up | PointDirection::Down => {
                        let sign = if matches!(direction, PointDirection::Up) {
                            1.
                        } else {
                            -1.
                        };
                        if adjust_q {
                            if !h.adjust_q {
                                return Err(Error::InvalidProfile);
                            }
                            q = (q * 2_f64.powf(sign / step)).clamp(Q_LIMITS[0], Q_LIMITS[1]);
                        } else {
                            if !h.move_y {
                                return Err(Error::InvalidProfile);
                            }
                            gain = (gain + sign * if fine { 0.1 } else { 0.5 })
                                .clamp(GAIN_DB_LIMITS[0], GAIN_DB_LIMITS[1]);
                        }
                    }
                }
            }
        }
        let mut band = Band::new(original.kind, frequency, gain, q)?;
        band.enabled = original.enabled;
        let mut result = self.clone();
        let target = if channel == 0 {
            &mut result
        } else {
            result.right.as_deref_mut().ok_or(Error::InvalidProfile)?
        };
        match target.mode {
            Mode::Parametric => *target.bands.get_mut(index).ok_or(Error::InvalidProfile)? = band,
            Mode::Graphic10 => {
                *target
                    .graphic
                    .octave
                    .get_mut(index)
                    .ok_or(Error::InvalidProfile)? = band.gain_db
            }
            Mode::Graphic15 => {
                *target
                    .graphic
                    .two_thirds
                    .get_mut(index)
                    .ok_or(Error::InvalidProfile)? = band.gain_db
            }
            Mode::Graphic31 => {
                *target
                    .graphic
                    .third
                    .get_mut(index)
                    .ok_or(Error::InvalidProfile)? = band.gain_db
            }
        }
        result.peak_bound(rate)?;
        Ok(result)
    }
}
#[cfg(test)]
#[path = "equalizer_editor_tests.rs"]
mod tests;
