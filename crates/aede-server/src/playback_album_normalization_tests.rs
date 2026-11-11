use super::*;
use crate::accounts_test_support::Fixture;
use crate::test_support::test_runtime;

#[cfg(unix)]
#[test]
fn frozen_album_gain_rejects_same_size_and_mtime_source_replacement() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let (references, paths) = super::super::normalization_tests::album(&fixture).await;
        let (sources, _) = current_sources_with_album(
            &fixture.0,
            &[EntityRef::parse_token(&references[0]).unwrap()],
            true,
        )
        .await
        .unwrap();
        let files = sources
            .iter()
            .map(|source| aede_core::playback::loudness::identity(&source.path).unwrap())
            .collect();
        let prepared = Prepared {
            sources,
            files,
            gain: None,
            peak_scope: "listening_stereo",
        };
        assert!(prepared.gain().is_ok());
        let previous = std::fs::metadata(&paths[1]).unwrap().modified().unwrap();
        let replacement = fixture.0.data_dir.join("replacement.wav");
        let mut bytes = std::fs::read(&paths[1]).unwrap();
        bytes[46] ^= 0x80;
        std::fs::write(&replacement, bytes).unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&replacement)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(previous))
            .unwrap();
        std::fs::rename(replacement, &paths[1]).unwrap();
        validate_source(&prepared.sources[1]).unwrap();
        assert!(
            prepared.gain().is_err(),
            "the frozen programme must retain the shared file-revision evidence"
        );
    });
}
