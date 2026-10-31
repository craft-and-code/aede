//! Explicit filter budgets; the standard mode retains previous coefficients and framing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ResamplingQuality {
    #[default]
    Standard,
    High,
}
impl ResamplingQuality {
    pub const ALL: [Self; 2] = [Self::Standard, Self::High];
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::High => "high",
        }
    }
    pub(crate) fn filter_frames(self) -> usize {
        match self {
            Self::Standard => 256,
            Self::High => 512,
        }
    }
}
