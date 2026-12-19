//! Shared captured playback profiles and source/post-mix processing, without an application.
#[cfg(feature = "profiles-json")]
mod album;
#[cfg(feature = "profiles-json")]
pub use album::{AlbumProfile, MAX_ALBUM_PROFILE_BYTES};
mod channel_post;
#[cfg(feature = "output")]
pub(crate) use channel_post::validate_output_filters;
mod correction;
mod media;
mod native_media;
pub use media::MediaProcessor;
pub use native_media::NativeMediaProcessor;
mod post;
mod profile;
#[cfg(feature = "profiles-json")]
mod render_json;
mod render_settings;
pub use correction::{AutoEqOrigin, CorrectionMetadata};
pub use render_settings::{BUFFER_MS_LIMITS, OUTPUT_RATES, RenderSettings, TARGET_LUFS_LIMITS};
#[cfg(feature = "profiles-json")]
mod autoeq;
#[cfg(feature = "profiles-json")]
pub use autoeq::{AutoEqSettings, MAX_AUTOEQ_BYTES};
mod session;
mod source;
mod speakers;
pub use post::PostProcessor;
pub use profile::{
    Normalization, PREAMP_DB_LIMITS, PROFILE_VERSION, PlaybackProfile, PreparedControls,
    SourceGain, SourceLevels, TARGET_LUFS,
};
pub use session::{PlaybackBlock, PlaybackSession};
pub use source::{ChannelPart, ChannelSourceProcessor, Part, SourceProcessor};
pub use speakers::{SpeakerMapper, decode_bus_frames};
mod frame_post;
pub use frame_post::FramePostProcessor;

#[cfg(feature = "profiles-json")]
mod correction_json;
#[cfg(feature = "profiles-json")]
mod equalizer_json;
#[cfg(feature = "profiles-json")]
mod equalizer_view;
#[cfg(feature = "profiles-json")]
mod profile_editor;
#[cfg(feature = "profiles-json")]
pub use profile_editor::MAX_EDITOR_REQUEST_BYTES;
#[cfg(feature = "profiles-json")]
mod effects_json;
#[cfg(feature = "profiles-json")]
mod pre_json;
#[cfg(feature = "profiles-json")]
pub use pre_json::{parse as parse_pre_downmix, value as pre_downmix_value};
#[cfg(feature = "profiles-json")]
mod effects_view;
#[cfg(feature = "profiles-json")]
mod profile_json;
#[cfg(feature = "profiles-json")]
pub use effects_view::diagnostics_json;

#[cfg(feature = "profiles-json")]
pub use aede_presets::UniqueJson as UniqueProfileJson;
#[cfg(feature = "profiles-json")]
pub use profile_json::MAX_PROFILE_BYTES;

#[cfg(feature = "profiles-json")]
mod presets;
#[cfg(feature = "profiles-json")]
pub use presets::{MAX_PRESET_DOCUMENT_BYTES, PresetStore};

#[cfg(feature = "profiles-json")]
mod room_json;
#[cfg(feature = "profiles-json")]
pub use room_json::Origin as RoomOrigin;
