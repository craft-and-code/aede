//! Persisted SACD source coordinates and cached native track metadata.
use crate::json::Json;

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
/// An exact track in a physical image, never a filesystem pathname.
pub struct Selection {
    /// Zero-based audio area.
    pub area: u8,
    /// Zero-based track in that area.
    pub track: u8,
    /// Original first 1/75-second frame in the area's timeline.
    pub first_frame: u32,
    /// Counted original duration in 1/75-second frames.
    pub frames: u32,
}
impl Selection {
    /// Shared decoder coordinates; this is not a second container parser.
    pub fn native(self) -> aede_audio::dsd::sacd::Selection {
        aede_audio::dsd::sacd::Selection {
            area: usize::from(self.area),
            track: usize::from(self.track),
            first_frame: self.first_frame,
            frames: self.frames,
        }
    }
    /// Persistent entity key; the physical pathname is kept separately.
    pub fn key(self, path: &str) -> String {
        format!("sacd:{}:{}:{path}", self.area, self.track)
    }
    /// Exact displayed duration, rounded down only at the presentation boundary.
    pub fn duration_ms(self) -> u64 {
        u64::from(self.frames) * 1000 / 75
    }
    pub(crate) fn json(self) -> Json {
        let mut value = Json::obj();
        value.set("area", u32::from(self.area).into());
        value.set("track", u32::from(self.track).into());
        value.set("first_frame", self.first_frame.into());
        value.set("frames", self.frames.into());
        value
    }
    pub(crate) fn parse(value: &Json) -> Result<Self, &'static str> {
        let area = value
            .field_u32("area")
            .and_then(|v| u8::try_from(v).ok())
            .filter(|v| *v < 2)
            .ok_or("invalid SACD area")?;
        let track = value
            .field_u32("track")
            .and_then(|v| u8::try_from(v).ok())
            .filter(|v| *v < 255)
            .ok_or("invalid SACD track")?;
        let first_frame = value
            .field_u32("first_frame")
            .ok_or("missing SACD first frame")?;
        let frames = value
            .field_u32("frames")
            .filter(|v| *v > 0)
            .ok_or("invalid SACD duration")?;
        first_frame
            .checked_add(frames)
            .ok_or("SACD frame extent overflow")?;
        Ok(Self {
            area,
            track,
            first_frame,
            frames,
        })
    }
}
/// Track text and positions read from the preferred source area.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Exact source coordinates.
    pub selection: Selection,
    /// One-based source position.
    pub number: u32,
    /// Source title; absent text remains absent.
    pub title: Option<String>,
}
/// Cached native TOC for rebuilding tracks without reopening an unchanged image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Metadata {
    /// Ordered source entries.
    pub tracks: Vec<Entry>,
}
impl Metadata {
    pub(crate) fn json(&self) -> Json {
        Json::Arr(
            self.tracks
                .iter()
                .map(|t| {
                    let mut v = t.selection.json();
                    v.set("number", t.number.into());
                    v.set("title", t.title.clone().map_or(Json::Null, Json::Str));
                    v
                })
                .collect(),
        )
    }
    pub(crate) fn parse(value: &Json) -> Result<Self, &'static str> {
        let Json::Arr(rows) = value else {
            return Err("invalid SACD track metadata");
        };
        if rows.is_empty() || rows.len() > 255 {
            return Err("invalid SACD track count");
        }
        let mut tracks: Vec<Entry> = Vec::new();
        for (index, row) in rows.iter().enumerate() {
            let selection = Selection::parse(row)?;
            let number = row
                .field_u32("number")
                .filter(|n| *n == index as u32 + 1)
                .ok_or("invalid SACD track number")?;
            if usize::from(selection.track) != index
                || tracks.last().is_some_and(|p| {
                    p.selection.area != selection.area
                        || selection.first_frame < p.selection.first_frame + p.selection.frames
                })
            {
                return Err("inconsistent SACD track metadata");
            }
            let title = match row.get("title") {
                Some(Json::Str(v)) => Some(v.clone()),
                Some(Json::Null) | None => None,
                _ => return Err("invalid SACD track title"),
            };
            tracks.push(Entry {
                selection,
                number,
                title,
            });
        }
        Ok(Self { tracks })
    }
}

#[cfg(test)]
#[path = "sacd_tests.rs"]
mod tests;
