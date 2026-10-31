//! Original canonical integer PCM bytes, before normalization to f32. Alternate/float forms stay unsupported.
use super::{Error, Result, wavpack_metadata::DigestMetadata};
use crate::integrity::{DigestEvidence, Verdict, hex};
use symphonia::core::{checksum::Md5, io::Monitor};
pub(super) struct Verifier {
    expected: Option<[u8; 16]>,
    hash: Md5,
    width: usize,
    verdict: Verdict,
    actual: Option<[u8; 16]>,
}
impl Verifier {
    pub fn new(metadata: DigestMetadata, lossless: bool, bits: u32) -> Self {
        let eligible = metadata.canonical_integer
            && !metadata.alternate
            && lossless
            && matches!(bits, 16 | 24 | 32);
        let verdict = if !eligible {
            Verdict::Unsupported
        } else if metadata.expected.is_none() {
            Verdict::MissingReference
        } else {
            Verdict::Pending
        };
        Self {
            expected: metadata.expected,
            hash: Md5::default(),
            width: (bits / 8) as usize,
            verdict,
            actual: None,
        }
    }
    pub fn push(&mut self, samples: &[i32]) -> Result<()> {
        if self.verdict != Verdict::Pending {
            return if self.verdict == Verdict::Failed {
                Err(Error("WavPack decoded MD5 mismatch".into()))
            } else {
                Ok(())
            };
        }
        if samples.is_empty() {
            let actual = self.hash.md5();
            self.actual = Some(actual);
            self.verdict = if Some(actual) == self.expected {
                Verdict::Verified
            } else {
                Verdict::Failed
            };
            if self.verdict == Verdict::Failed {
                return Err(Error("WavPack decoded MD5 mismatch".into()));
            }
        } else {
            for sample in samples {
                self.hash
                    .process_buf_bytes(&sample.to_le_bytes()[..self.width]);
            }
        }
        Ok(())
    }
    pub fn evidence(&self) -> DigestEvidence {
        DigestEvidence {
            algorithm: "md5",
            verdict: self.verdict,
            expected: self.expected.map(|v| hex(&v)),
            actual: self.actual.map(|v| hex(&v)),
        }
    }
}
