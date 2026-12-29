use super::Error;
pub const MAX_MEASUREMENT_BYTES: usize = 256 * 1024;
pub const MAX_POINTS: usize = 4096;
/// One Hz/magnitude-dB point; phase is deliberately not inferred.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub hz: f64,
    pub db: f64,
}
/// User-imported REW/FRD magnitude data in strictly increasing Hz order.
#[derive(Clone, Debug, PartialEq)]
pub struct Measurement {
    points: Vec<Point>,
}
impl Measurement {
    /// Accept whitespace-separated Hz/dB and optional finite phase, plus #/* comments.
    /// No unit conversion, decimal-comma guessing or silent row dropping is performed.
    pub fn parse(text: &str) -> Result<Self, Error> {
        if text.len() > MAX_MEASUREMENT_BYTES {
            return Err(Error::Limits);
        }
        let mut points = Vec::new();
        for line in text.lines() {
            let line = line.trim().trim_start_matches('\u{feff}').trim_start();
            if line.is_empty() || line.starts_with(['#', '*']) {
                continue;
            }
            let fields: Vec<_> = line.split_whitespace().collect();
            if !(2..=3).contains(&fields.len()) {
                return Err(Error::Measurement);
            }
            let mut values = Vec::new();
            for field in fields {
                let value = field.parse::<f64>().map_err(|_| Error::Measurement)?;
                if !value.is_finite() {
                    return Err(Error::Measurement);
                }
                values.push(value);
            }
            points.push(Point {
                hz: values[0],
                db: values[1],
            });
            if points.len() > MAX_POINTS {
                return Err(Error::Limits);
            }
        }
        Self::new(points)
    }
    pub fn new(points: Vec<Point>) -> Result<Self, Error> {
        if !(16..=MAX_POINTS).contains(&points.len()) {
            return Err(Error::Limits);
        }
        if points.iter().any(|p| {
            !p.hz.is_finite()
                || !p.db.is_finite()
                || !(1. ..=192000.).contains(&p.hz)
                || !(-180. ..=180.).contains(&p.db)
        }) || points.windows(2).any(|p| p[0].hz >= p[1].hz)
        {
            return Err(Error::Measurement);
        }
        Ok(Self { points })
    }
    pub fn points(&self) -> &[Point] {
        &self.points
    }
    /// Log-frequency magnitude interpolation only inside measured coverage.
    pub fn at(&self, hz: f64) -> Result<f64, Error> {
        if !hz.is_finite() {
            return Err(Error::Measurement);
        }
        let first = self.points.first().ok_or(Error::Coverage)?;
        let last = self.points.last().ok_or(Error::Coverage)?;
        if hz < first.hz || hz > last.hz {
            return Err(Error::Coverage);
        }
        let right = self.points.partition_point(|p| p.hz < hz);
        let b = self.points.get(right).ok_or(Error::Coverage)?;
        if right == 0 || b.hz == hz {
            return Ok(b.db);
        }
        let a = self.points.get(right - 1).ok_or(Error::Coverage)?;
        Ok(a.db + (b.db - a.db) * (hz / a.hz).ln() / (b.hz / a.hz).ln())
    }
}
#[cfg(test)]
#[path = "measurement_tests.rs"]
mod tests;
