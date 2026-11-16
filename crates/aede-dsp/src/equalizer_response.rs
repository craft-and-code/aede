//! Absolute impulse-sum bounds from stable biquad poles, including repeated poles.
use super::Error;
use biquad::Coefficients;
// A stable second-order impulse obeys h[n] = -a1*h[n-1] - a2*h[n-2].
// Sum absolute geometric envelopes of its real or conjugate pole residues.
// This bounds sample-domain transients, unlike a frequency-response maximum.
pub(crate) fn l1_bound(c: Coefficients<f64>) -> Result<f64, Error> {
    let h0 = c.b0;
    let h1 = c.b1 - c.a1 * h0;
    let h2 = c.b2 - c.a1 * h1 - c.a2 * h0;
    let discriminant = c.a1 * c.a1 - 4. * c.a2;
    let envelope = |radius: f64, residual: f64| {
        // Near repeated poles the two residues may diverge while their sum
        // stays finite. The divided difference is bounded by n*r^(n-1).
        let decay = 1. - radius;
        h1.abs() / decay + residual / decay.powi(2)
    };
    let tail = if discriminant < 0. {
        let radius = c.a2.sqrt();
        if !(0. ..1.).contains(&radius) {
            return Err(Error::InvalidProfile);
        }
        let cosine = -c.a1 / (2. * radius);
        let sine = (-discriminant).sqrt() / (2. * radius);
        let b = (h2 / radius - h1 * cosine) / sine;
        let residual = (h2 - radius * cosine * h1).hypot(radius * sine * h1);
        (h1.hypot(b) / (1. - radius)).min(envelope(radius, residual))
    } else {
        let root = discriminant.max(0.).sqrt();
        let r1 = (-c.a1 + root) / 2.;
        let r2 = (-c.a1 - root) / 2.;
        let radius = r1.abs().max(r2.abs()).max(c.a2.max(0.).sqrt());
        if radius >= 1. {
            return Err(Error::InvalidProfile);
        }
        let repeated_bound = envelope(radius, (h2 - r1 * h1).abs());
        if root > 1e-7 {
            let a = (h2 - r2 * h1) / (r1 - r2);
            let b = h1 - a;
            (a.abs() / (1. - r1.abs()) + b.abs() / (1. - r2.abs())).min(repeated_bound)
        } else {
            repeated_bound
        }
    };
    let bound = h0.abs() + tail;
    if !bound.is_finite() {
        return Err(Error::InvalidProfile);
    }
    Ok(bound.max(1.))
}
