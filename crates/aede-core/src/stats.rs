//! Statistics on the catalog.
//!
//! Everything is computed on demand from the in-memory catalog: no aggregate
//! value is stored, so none can drift out of sync.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use crate::model::{self, Catalog, EntityKind, Id};

/// Named breakdown entry: `(label, count, size in bytes)`.
#[derive(Debug, Clone, PartialEq)]
pub struct Bucket {
    /// Name of the slice as it is shown, already formatted (`FLAC`, `44.1 kHz`, `1970`).
    pub label: String,
    /// How many items fall into this slice.
    pub count: usize,
    /// Disk space these items occupy, saturating at `u64::MAX` if their sum exceeds it.
    /// A breakdown can be read by weight and not only by number.
    pub bytes: u64,
}

/// Physical sources and playable placements attributed to a catalogue folder.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct SourceTotals {
    /// Physical files, including entries without a track.
    pub files: usize,
    /// Playable placements in those files.
    pub tracks: usize,
    /// Sum of their known programme durations, in milliseconds.
    pub duration_ms: u64,
    /// Size of the selected physical files in bytes, counted once each.
    pub bytes: u64,
}

/// When no root is supplied, count retained files outside all watched roots.
pub fn root_totals(catalog: &Catalog, root: Option<&str>) -> SourceTotals {
    let mut totals = SourceTotals::default();
    let mut ids = HashSet::new();
    for file in &catalog.files {
        let under = |root: &str| crate::text::is_under(&file.path, root);
        let selected = match root {
            Some(root) => under(root),
            None => !catalog.roots.iter().any(|root| under(root.as_str())),
        };
        if selected {
            ids.insert(file.id);
            totals.files += 1;
            totals.bytes = totals.bytes.saturating_add(file.source_bytes());
        }
    }
    for track in catalog
        .tracks
        .iter()
        .filter(|track| ids.contains(&track.file_id))
    {
        totals.tracks += 1;
        totals.duration_ms = totals
            .duration_ms
            .saturating_add(track.duration_ms.unwrap_or(0));
    }
    totals
}

/// Artist origins by area, qualifying homonyms with their source country code.
pub fn country_buckets(catalog: &Catalog, held: &crate::sources::Sources) -> Vec<Bucket> {
    let places = crate::places::countries(catalog, held);
    let mut names = BTreeSet::new();
    let homonyms: BTreeSet<_> = places
        .iter()
        .map(|place| place.name.as_str())
        .filter(|name| !names.insert(*name))
        .collect();
    places
        .iter()
        .map(|place| {
            let label = match &place.code {
                Some(code) if homonyms.contains(place.name.as_str()) => {
                    format!("{} ({})", place.name, code.to_ascii_uppercase())
                }
                _ => place.name.clone(),
            };
            Bucket {
                label,
                count: place.artists.len(),
                bytes: 0,
            }
        })
        .collect()
}

/// Snapshot of what the catalog contains, recomputed on each call.
#[derive(Debug, Clone, Default)]
pub struct Stats {
    /// Audio files seen on disk, whether or not they could be attached to anything.
    pub files: usize,
    /// Local track placements held by the catalog, including image selections.
    pub tracks: usize,
    /// Albums, EPs and singles reconstructed from the tags.
    pub releases: usize,
    /// Releases gathering several artists rather than one, and so excluded from a discography.
    pub compilations: usize,
    /// Distinct artists, all roles taken together.
    pub artists: usize,
    /// Artists credited as an album artist or retained as the primary album artist.
    pub album_artists: usize,
    /// Distinct record labels credited across the releases.
    pub labels: usize,
    /// Distinct genres in use, after the tags have been normalized.
    pub genres: usize,
    /// Cumulative playing time of the library, in milliseconds, saturating at `u64::MAX`.
    pub total_duration_ms: u64,
    /// Space the audio files take up on disk, in bytes, saturating at `u64::MAX`.
    /// Cover art is not counted.
    pub total_bytes: u64,
    /// Tracks with no identified album.
    pub orphan_tracks: usize,

    /// Files grouped by container format, the untagged ones landing under `unknown`.
    pub by_codec: Vec<Bucket>,
    /// Files grouped by perceived quality, following [`QualityTier`].
    pub by_quality: Vec<Bucket>,
    /// Files grouped by positive sampling frequency.
    pub by_sample_rate: Vec<Bucket>,
    /// Releases grouped by decade of publication, undated ones gathered under a separate label.
    pub by_decade: Vec<Bucket>,

    /// Share of releases having cover art (embedded or in the folder).
    ///
    /// This field and the three that follow are proportions between 0 and 1, not percentages;
    /// the display layer decides how to present them.
    pub cover_ratio: f64,
    /// Share of tracks carrying a year.
    pub year_ratio: f64,
    /// Share of tracks carrying at least one genre.
    pub genre_ratio: f64,
    /// Share of tracks carrying a syntactically valid MusicBrainz recording UUID.
    pub mbid_ratio: f64,
}

/// Quality class, as a listener perceives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QualityTier {
    /// Lossless beyond CD: more than 48 kHz or more than 16 bits.
    HiRes,
    /// Lossless, CD quality or below.
    Lossless,
    /// Lossy, 256 kbps or more.
    LossyHigh,
    /// Lossy, below 256 kbps.
    LossyLow,
    /// There is too little information to establish an encoding or quality tier.
    Unknown,
}

impl QualityTier {
    /// Wording of the tier for a listing or a breakdown, in a form the reader can act on.
    pub fn label(self) -> &'static str {
        match self {
            QualityTier::HiRes => "Hi-res",
            QualityTier::Lossless => "Lossless (CD)",
            QualityTier::LossyHigh => "Lossy (>= 256 kbps)",
            QualityTier::LossyLow => "Lossy (< 256 kbps)",
            QualityTier::Unknown => "Unknown",
        }
    }
}

/// Ranks a file from what its audio properties actually establish.
///
/// A lossy tier needs a bitrate. The CD-quality bucket needs a known rate and bit depth,
/// while either property can establish high resolution on its own.
pub fn quality_tier(props: &crate::tags::AudioProperties) -> QualityTier {
    match props.known_losslessness() {
        Some(true) if props.is_hi_res() => QualityTier::HiRes,
        Some(true)
            if props.sample_rate.is_some_and(|rate| rate > 0)
                && props.bit_depth.is_some_and(|bits| bits > 0) =>
        {
            QualityTier::Lossless
        }
        None | Some(true) => QualityTier::Unknown,
        Some(false) => match props.bitrate_kbps {
            Some(kbps) if kbps >= 256 => QualityTier::LossyHigh,
            Some(kbps) if kbps > 0 => QualityTier::LossyLow,
            _ => QualityTier::Unknown,
        },
    }
}

/// Runs through the whole catalog and produces the counts, breakdowns and completeness ratios.
///
/// The cost grows with the size of the library; call it when the catalog has settled rather than
/// after each change.
pub fn compute(catalog: &Catalog) -> Stats {
    let mut stats = Stats {
        files: catalog.files.len(),
        tracks: catalog.tracks.len(),
        releases: catalog.releases.len(),
        compilations: catalog.releases.iter().filter(|r| r.is_compilation).count(),
        artists: catalog.artists.len(),
        labels: catalog.labels.len(),
        genres: catalog.genres.len(),
        total_duration_ms: catalog.total_duration_ms(),
        total_bytes: catalog.total_size(),
        orphan_tracks: catalog
            .tracks
            .iter()
            .filter(|t| t.release_id.is_none())
            .count(),
        ..Default::default()
    };

    stats.album_artists = catalog
        .releases
        .iter()
        .filter_map(|r| r.album_artist_id)
        .chain(catalog.credits.iter().filter_map(|credit| {
            (credit.entity_kind == EntityKind::Release && credit.role == "album")
                .then_some(credit.artist_id)
        }))
        .collect::<BTreeSet<_>>()
        .len();

    // --- Per-file breakdowns ----------------------------------------------
    let mut codecs: BTreeMap<String, (usize, u64)> = BTreeMap::new();
    let mut qualities: BTreeMap<&'static str, (usize, u64)> = BTreeMap::new();
    let mut rates: BTreeMap<u32, (usize, u64)> = BTreeMap::new();

    for file in &catalog.files {
        let codec = file.properties.codec.trim();
        let codec = if codec.is_empty() {
            "unknown".to_string()
        } else {
            codec.to_uppercase()
        };
        let entry = codecs.entry(codec).or_default();
        entry.0 += 1;
        entry.1 = entry.1.saturating_add(file.source_bytes());

        let tier = quality_tier(&file.properties).label();
        let entry = qualities.entry(tier).or_default();
        entry.0 += 1;
        entry.1 = entry.1.saturating_add(file.source_bytes());

        if let Some(rate) = file.properties.sample_rate.filter(|&rate| rate > 0) {
            let entry = rates.entry(rate).or_default();
            entry.0 += 1;
            entry.1 = entry.1.saturating_add(file.source_bytes());
        }
    }

    stats.by_codec = sorted_buckets(codecs.into_iter());
    stats.by_quality = sorted_buckets(qualities.into_iter().map(|(k, v)| (k.to_string(), v)));
    stats.by_sample_rate = rates
        .into_iter()
        .map(|(rate, (count, bytes))| Bucket {
            label: format_rate(rate),
            count,
            bytes,
        })
        .collect();

    // --- Breakdown by decade ----------------------------------------------
    let mut decades: BTreeMap<(bool, u32), (usize, BTreeSet<Id>)> = BTreeMap::new();
    for release in &catalog.releases {
        let decade = release
            .year
            .filter(|&year| year != 0)
            .map(|year| (year / 10) * 10);
        let entry = decades
            .entry((decade.is_none(), decade.unwrap_or_default()))
            .or_default();
        entry.0 += 1;
        entry.1.extend(
            release
                .track_ids
                .iter()
                .filter_map(|&id| catalog.track(id))
                .map(|track| track.file_id),
        );
    }
    stats.by_decade = decades
        .into_iter()
        .map(|((undated, decade), (count, files))| Bucket {
            label: if undated {
                "No year".into()
            } else {
                decade.to_string()
            },
            count,
            bytes: files
                .into_iter()
                .filter_map(|id| catalog.file(id))
                .map(|file| file.source_bytes())
                .fold(0, u64::saturating_add),
        })
        .collect();

    // --- Completeness rates -----------------------------------------------
    let with_cover = catalog
        .releases
        .iter()
        .filter(|release| catalog.release_has_cover(release))
        .count();
    stats.cover_ratio = ratio(with_cover, catalog.releases.len());

    let with_year = catalog
        .tracks
        .iter()
        .filter(|track| {
            catalog
                .track_date(track)
                .is_some_and(|(_, year)| year.is_some())
        })
        .count();
    stats.year_ratio = ratio(with_year, catalog.tracks.len());

    let with_genre = catalog
        .genre_links
        .iter()
        .flat_map(|link| catalog.genre_track_members(link).iter().copied())
        .collect::<BTreeSet<Id>>()
        .len();
    stats.genre_ratio = ratio(with_genre, catalog.tracks.len());

    let with_mbid = catalog
        .tracks
        .iter()
        .filter(|track| {
            track
                .mbid
                .as_deref()
                .is_some_and(|id| crate::musicbrainz::valid_id(id.trim()))
        })
        .count();
    stats.mbid_ratio = ratio(with_mbid, catalog.tracks.len());

    stats
}

/// The most present artists, by number of distinct tracks they are audible on.
///
/// Writing and production credits are excluded on purpose: a songwriter who
/// never performs would otherwise outrank the singers of their own catalog.
/// Those credits remain visible on the artist page and in [`top_writers`].
///
/// We count tracks, not credits: an artist who is both performer and composer
/// of a piece must not count it twice.
pub fn top_artists(catalog: &Catalog, limit: usize) -> Vec<(Id, usize)> {
    top_by_credit(catalog, limit, |credit| {
        matches!(
            credit.entity_kind,
            EntityKind::Track | EntityKind::Recording
        ) && model::is_performing_role(&credit.role)
    })
}

/// The most credited writers and producers, by number of distinct tracks.
/// Release, recording and work credits cover the applicable local tracks.
pub fn top_writers(catalog: &Catalog, limit: usize) -> Vec<(Id, usize)> {
    top_by_credit(catalog, limit, |credit| {
        matches!(
            credit.role.as_str(),
            "composer"
                | "writer"
                | "lyricist"
                | "arranger"
                | "producer"
                | "co_producer"
                | "executive_producer"
        )
    })
}

fn top_by_credit(
    catalog: &Catalog,
    limit: usize,
    includes: impl Fn(&model::Credit) -> bool,
) -> Vec<(Id, usize)> {
    let mut sets: BTreeMap<Id, std::collections::BTreeSet<Id>> = BTreeMap::new();
    for credit in catalog.credits.iter().filter(|credit| includes(credit)) {
        let mut tracks = catalog.tracks_for_credit(credit);
        if let Some(first) = tracks.next() {
            sets.entry(credit.artist_id)
                .or_default()
                .extend(std::iter::once(first).chain(tracks));
        }
    }
    let counts = sets.into_iter().map(|(id, set)| (id, set.len())).collect();
    top(counts, limit)
}

/// The most represented genres, by number of tracks.
pub fn top_genres(catalog: &Catalog, limit: usize) -> Vec<(Id, usize)> {
    let mut sets: BTreeMap<Id, std::collections::BTreeSet<Id>> = BTreeMap::new();
    for link in &catalog.genre_links {
        for &track in catalog.genre_track_members(link) {
            sets.entry(link.genre_id).or_default().insert(track);
        }
    }
    top(
        sets.into_iter().map(|(id, set)| (id, set.len())).collect(),
        limit,
    )
}

/// The catalogue's labels, ranked by number of distinct releases.
pub fn top_labels(catalog: &Catalog, limit: usize) -> Vec<(Id, usize)> {
    let mut counts: BTreeMap<Id, usize> =
        catalog.labels.iter().map(|label| (label.id, 0)).collect();
    let mut counted = HashSet::new();
    for release in &catalog.releases {
        counted.clear();
        for &label_id in &release.label_ids {
            if counted.insert(label_id) {
                *counts.entry(label_id).or_insert(0) += 1;
            }
        }
    }
    top(counts, limit)
}

fn top(counts: BTreeMap<Id, usize>, limit: usize) -> Vec<(Id, usize)> {
    let mut list: Vec<(Id, usize)> = counts.into_iter().collect();
    // On a tie, the smallest identifier comes first: stable result.
    list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    list.truncate(limit);
    list
}

fn sorted_buckets(items: impl Iterator<Item = (String, (usize, u64))>) -> Vec<Bucket> {
    let mut list: Vec<Bucket> = items
        .map(|(label, (count, bytes))| Bucket {
            label,
            count,
            bytes,
        })
        .collect();
    list.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.label.cmp(&b.label)));
    list
}

fn ratio(part: usize, total: usize) -> f64 {
    if total == 0 {
        0.0
    } else {
        part as f64 / total as f64
    }
}

fn format_rate(rate: u32) -> String {
    let khz = rate / 1000;
    let hz = rate % 1000;
    if hz == 0 {
        format!("{khz} kHz")
    } else {
        let fraction = format!("{hz:03}");
        format!("{khz}.{} kHz", fraction.trim_end_matches('0'))
    }
}

#[cfg(test)]
#[path = "stats_tests.rs"]
mod tests;
