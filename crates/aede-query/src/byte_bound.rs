use std::cmp::Ordering;

use super::{QueryError, error};

/// A decimal bound on a file size, retaining full byte precision.
#[derive(Debug, Clone)]
pub struct ByteBound {
    raw: String,
    // Position of the decimal point relative to the first significant digit.
    point: i64,
    digits: String,
    whole: Option<u64>,
}

impl ByteBound {
    /// Parse a nonnegative decimal or an omitted range endpoint.
    pub fn parse(raw: &str) -> Result<Option<Self>, QueryError> {
        let raw = raw.trim();
        if raw.is_empty() {
            return Ok(None);
        }
        // Keep the existing decimal grammar and finite admission. The floating
        // result is only used for validation, never for a byte comparison.
        let approximate: f64 = raw
            .parse()
            .map_err(|_| error(format!("\"{raw}\" is not a number")))?;
        if !approximate.is_finite() {
            return Err(error(format!("\"{raw}\" must be finite and nonnegative")));
        }
        let unsigned = raw.strip_prefix(['+', '-']).unwrap_or(raw);
        let (coefficient, exponent) = unsigned.split_once(['e', 'E']).unwrap_or((unsigned, "0"));
        let (whole, fractional) = coefficient.split_once('.').unwrap_or((coefficient, ""));
        let digits = format!("{whole}{fractional}");
        let significant = digits.trim_start_matches('0');
        if significant.is_empty() {
            return Ok(Some(Self {
                raw: raw.into(),
                point: i64::MIN,
                digits: String::new(),
                whole: Some(0),
            }));
        }
        if raw.starts_with('-') {
            return Err(error(format!("\"{raw}\" must be finite and nonnegative")));
        }
        let exponent = exponent.parse::<i64>().unwrap_or_else(|_| {
            if exponent.starts_with('-') {
                i64::MIN
            } else {
                i64::MAX
            }
        });
        let leading_zeros = digits.len() - significant.len();
        let point = exponent.saturating_add(whole.len() as i64 - leading_zeros as i64);
        let digits = significant.trim_end_matches('0').to_owned();
        let whole = match point {
            ..=0 => Some(0),
            1..=20 => {
                let end = (point as usize).min(digits.len());
                digits[..end]
                    .parse::<u64>()
                    .ok()
                    .and_then(|prefix| prefix.checked_mul(10_u64.pow(point as u32 - end as u32)))
            }
            _ => None,
        };
        Ok(Some(Self {
            raw: raw.into(),
            point,
            digits,
            whole,
        }))
    }

    /// The original trimmed spelling for serializing the expression.
    pub fn as_str(&self) -> &str {
        &self.raw
    }

    /// Compare the supplied integer byte count against this bound.
    pub fn compare_to_bytes(&self, bytes: u64) -> Ordering {
        let Some(whole) = self.whole else {
            return Ordering::Less;
        };
        bytes.cmp(&whole).then_with(|| {
            if !self.digits.is_empty() && self.digits.len() as i64 > self.point {
                Ordering::Less
            } else {
                Ordering::Equal
            }
        })
    }
}

impl PartialEq for ByteBound {
    fn eq(&self, other: &Self) -> bool {
        self.partial_cmp(other) == Some(Ordering::Equal)
    }
}

impl PartialOrd for ByteBound {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some((self.point, &self.digits).cmp(&(other.point, &other.digits)))
    }
}
