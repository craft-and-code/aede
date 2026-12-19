//! Preserve profile presence semantics for each request while sharing JSON validation.

use aede_audio::playback::UniqueProfileJson;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

pub(super) fn deserialize<'de, D: Deserializer<'de>>(input: D) -> Result<Option<Value>, D::Error> {
    UniqueProfileJson::deserialize(input).map(|value| Some(value.into_value()))
}

pub(super) fn optional<'de, D: Deserializer<'de>>(input: D) -> Result<Option<Value>, D::Error> {
    Option::<UniqueProfileJson>::deserialize(input)
        .map(|value| value.map(UniqueProfileJson::into_value))
}
