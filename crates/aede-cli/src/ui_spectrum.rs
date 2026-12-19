//! Reusable bounded terminal spectrum component; its accent matches Phémios' default #d8f36a.
use crate::ui;
use aede_dsp::SPECTRUM_BANDS;
pub(crate) const HEIGHT: usize = 10;
pub(crate) const MAX_COLUMNS: usize = 4096;
pub(crate) const DISPLAY_BANDS: usize = 12;
const ACCENT_SGR: &str = "38;2;216;243;106";
pub(crate) fn rows(
    levels: &[f64; SPECTRUM_BANDS],
    peaks: &[f64; SPECTRUM_BANDS],
    columns: usize,
    color: bool,
) -> [String; HEIGHT] {
    let columns = columns.clamp(1, MAX_COLUMNS);
    // Leave room for two-cell segments and a gap; merge neighbouring frequency
    // ranges on a narrow terminal rather than omitting the highest bands.
    let shown = DISPLAY_BANDS.min((columns + 1) / 3).max(1);
    let gap = usize::from(shown > 1);
    let bar_columns = columns - gap * (shown - 1);
    std::array::from_fn(|row| {
        let from_bottom = HEIGHT - row - 1;
        let mut line = String::with_capacity(columns * 3);
        for index in 0..shown {
            if index > 0 {
                for _ in 0..gap {
                    line.push(' ');
                }
            }
            let first_band = index * SPECTRUM_BANDS / shown;
            let next_band = (index + 1) * SPECTRUM_BANDS / shown;
            let level = levels[first_band..next_band]
                .iter()
                .copied()
                .fold(0.0_f64, f64::max);
            let peak = peaks[first_band..next_band]
                .iter()
                .copied()
                .fold(0.0_f64, f64::max);
            let full = (level.clamp(0.0, 1.0) * HEIGHT as f64).round() as usize;
            let marker = peak.clamp(0.0, 1.0) * HEIGHT as f64;
            let (symbol, code) = if from_bottom < full {
                ('▆', ACCENT_SGR)
            } else if marker >= 0.5 && from_bottom == (marker as usize).min(HEIGHT - 1) {
                ('▔', "0")
            } else {
                (' ', "0")
            };
            let width = (index + 1) * bar_columns / shown - index * bar_columns / shown;
            let segment: String = std::iter::repeat_n(symbol, width).collect();
            if symbol == ' ' {
                line.push_str(&segment);
            } else {
                line.push_str(&ui::colorize_with_color(code, &segment, color));
            }
        }
        line
    })
}
