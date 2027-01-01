use super::*;

#[test]
fn media_types_describe_original_containers_instead_of_requesting_transcoding() {
    for (container, codec, expected_suffix, expected_type) in [
        ("wav", "pcm", "wav", "audio/wav"),
        ("mp4", "alac", "m4a", "audio/mp4"),
        ("ogg", "opus", "ogg", "audio/ogg"),
        ("matroska", "flac", "mka", "audio/x-matroska"),
        ("", "flac", "flac", "audio/flac"),
        ("unknown", "unknown", "bin", "application/octet-stream"),
    ] {
        let properties = AudioProperties {
            container: container.into(),
            codec: codec.into(),
            ..AudioProperties::default()
        };
        assert_eq!(suffix(&properties), expected_suffix);
        assert_eq!(content_type(&properties), expected_type);
    }
}
