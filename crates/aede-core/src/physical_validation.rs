use super::*;
use aede_physical::{grade, text};
fn date(value: &str) -> bool {
    value.is_empty() || value.len() == 10 && value.parse::<jiff::civil::Date>().is_ok()
}
impl aede_physical::InventoryItem for Item {
    fn parent(&self) -> Option<&str> {
        self.parent.as_deref()
    }
    fn status(&self) -> &str {
        &self.status
    }
    fn estimated(&self) -> Option<&Money> {
        self.estimated.as_ref()
    }
    fn expected(&self) -> &[Expected] {
        &self.expected
    }
    fn date(value: &str) -> bool {
        date(value)
    }
    fn valid_source(s: &str) -> bool {
        s.strip_prefix("https://coverartarchive.org/release/")
            .or_else(|| s.strip_prefix("https://coverartarchive.org/release-group/"))
            .is_some_and(crate::musicbrainz::valid_id)
    }
    fn validate_item(&self) -> Result<(), &'static str> {
        let i = self;
        if i.title.trim().is_empty() || !text(&i.title, 512) || !text(&i.artist, 512) {
            return Err("invalid physical copy identity");
        }
        if ![
            "vinyl",
            "cassette",
            "cd",
            "sacd",
            "dvd",
            "bluray",
            "minidisc",
            "reel",
            "eight_track",
            "boxset",
            "book",
            "poster",
            "accessory",
            "other",
        ]
        .contains(&i.format.as_str())
            || !aede_physical::valid_status(&i.status)
        {
            return Err("invalid physical format or ownership status");
        }
        if [
            &i.edition,
            &i.label,
            &i.catalogue_number,
            &i.country,
            &i.matrix,
            &i.location,
        ]
        .iter()
        .any(|v| !text(v, 1024))
        {
            return Err("physical copy fields exceed their limits");
        }
        // Keep the first reported error stable for clients correcting several fields.
        let observations = aede_physical::Observations {
            barcode: &i.barcode,
            notes: &i.notes,
            tags: &i.tags,
            details: &i.details,
            acquisition: &i.acquisition,
            estimated: &i.estimated,
            asking: &i.asking,
            sold: &i.sold,
            sold_at: &i.sold_at,
            year: i.year,
        };
        observations.validate_fields()?;
        let c = &i.condition;
        if [&c.media, &c.sleeve, &c.case, &c.booklet]
            .iter()
            .any(|v| !grade(v))
            || ["Generic", "None"].contains(&c.media.as_str())
            || !text(&c.defects, 8192)
            || !date(&c.inspected)
            || [
                i.wear.edges,
                i.wear.ring,
                i.wear.creases,
                i.wear.fading,
                i.wear.scuffs,
            ]
            .iter()
            .any(|v| *v > 100)
        {
            return Err("invalid physical condition or wear");
        }
        observations.validate_amounts(date)?;
        if i.musicbrainz
            .as_ref()
            .is_some_and(|v| !crate::musicbrainz::valid_id(v))
            || i.discogs
                .is_some_and(|v| v == 0 || v > 9_007_199_254_740_991)
            || i.digital_reference
                .as_ref()
                .is_some_and(|v| !v.starts_with("release:") || !text(v, 4096) || v.len() == 8)
        {
            return Err("invalid physical edition link");
        }
        Ok(())
    }
}
