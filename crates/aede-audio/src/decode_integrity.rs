//! Decoder-scoped evidence; reaching EOF alone never invents a decoded-audio checksum.
use super::*;
use crate::integrity::{DigestEvidence, SourceReport, Verdict, hex};
#[derive(Default)]
pub(super) struct Progress {
    pub frames: u64,
    pub completed: bool,
    pub failed: bool,
    pub interrupted: bool,
}
impl PcmStreamDecoder {
    pub fn integrity(&self) -> SourceReport {
        let (codec, scope, known_length, checksum, digest) = match &self.source {
            StreamSource::Pcm(p) => {
                let digest = if p.strict_codec == Some("FLAC") {
                    DigestEvidence {
                        algorithm: "md5",
                        verdict: match p.digest_reference {
                            None => Verdict::MissingReference,
                            Some(_) => p.digest_verdict,
                        },
                        expected: p.digest_reference.map(|v| hex(&v)),
                        actual: None,
                    }
                } else {
                    DigestEvidence::unsupported()
                };
                (
                    p.strict_codec.unwrap_or("PCM/other"),
                    "audio_stream",
                    p.expected_frames.is_some() || p.strict_codec == Some("Opus"),
                    if p.strict_codec == Some("FLAC") {
                        Verdict::Pending
                    } else {
                        Verdict::Unsupported
                    },
                    digest,
                )
            }
            StreamSource::Native(p) => (
                p.info().kind.label(),
                "audio_stream",
                p.info().frames.is_some(),
                if p.info().kind == crate::native::Kind::WavPack {
                    Verdict::Pending
                } else {
                    Verdict::Unsupported
                },
                p.digest_evidence(),
            ),
            StreamSource::Vorbis(_) => (
                "Vorbis",
                "audio_stream",
                false,
                Verdict::Unsupported,
                DigestEvidence::unsupported(),
            ),
            StreamSource::Dsd(p) => (
                p.info().container,
                if p.info().container.contains("SACD") {
                    "image_selection"
                } else {
                    "audio_stream"
                },
                true,
                Verdict::Unsupported,
                DigestEvidence::unsupported(),
            ),
        };
        let progress = &self.progress;
        let skipped_prefix = matches!(&self.source, StreamSource::Pcm(p) if p.seek_origin.is_some_and(|origin| origin > 0));
        let covered = !skipped_prefix
            && (progress.completed
                || match &self.source {
                    StreamSource::Pcm(p) => {
                        p.decoder_eof && p.expected_frames == Some(p.decoded_frames)
                    }
                    StreamSource::Native(p) => {
                        p.digest_evidence().actual.is_some()
                            && p.info().frames == Some(progress.frames)
                    }
                    _ => false,
                });
        let structure = if covered && known_length {
            Verdict::Verified
        } else if progress.failed {
            Verdict::Failed
        } else if progress.interrupted || skipped_prefix {
            Verdict::Partial
        } else if covered {
            Verdict::Unsupported
        } else {
            Verdict::Pending
        };
        let checksum = if checksum == Verdict::Pending {
            if covered {
                Verdict::Verified
            } else if progress.failed || progress.interrupted || skipped_prefix {
                Verdict::Partial
            } else {
                Verdict::Pending
            }
        } else {
            checksum
        };
        let mut digest = digest;
        if digest.verdict == Verdict::Pending && (progress.failed || progress.interrupted) {
            digest.verdict = Verdict::Partial;
        }
        SourceReport {
            codec,
            scope,
            decoded_frames: progress.frames,
            completed: covered,
            structure,
            container_checksum: checksum,
            decoded_digest: digest,
        }
    }
}
