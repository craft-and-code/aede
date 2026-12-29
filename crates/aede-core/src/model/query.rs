//! Reading the graph.
//!
//! Every question a command asks of the catalog lands here, and nothing in this
//! file changes anything: the whole module takes `&self`. That is the point of
//! keeping it apart from `build` — a query that had to mutate would be a design
//! mistake, and here it would not even compile.
//!
//! Two rules run through all of it. A lookup that can match several things
//! returns all of them together with how it matched ([`TitleMatch`]), because a
//! command must never pick one answer out of several in silence. And a figure
//! about an artist says which class of role it counts: being audible on a
//! record and having written it are not the same fact.

use std::collections::{BTreeMap, BTreeSet};

use crate::{tags::AudioProperties, text};

use super::{
    Artist, AudioFile, Catalog, Credit, EntityKind, Genre, GenreLink, Id, Label, Recording,
    Relation, Release, ReleaseGroup, Track, Work, is_performing_role,
};

#[cfg(test)]
#[path = "query_storage_tests.rs"]
mod storage_tests;

// Presentation windows retain catalogue identifiers and contain only the
// rows they use, ordered by identifier. Full graphs keep constant-time access.
fn by_id<T>(rows: &[T], id: Id, key: impl Fn(&T) -> Id) -> Option<&T> {
    rows.get(id as usize)
        .filter(|row| key(row) == id)
        .or_else(|| {
            rows.binary_search_by_key(&id, key)
                .ok()
                .map(|index| &rows[index])
        })
}

impl Catalog {
    /// Physical bytes of distinct source files for an edition or one normalized disc.
    /// Shared images count once; missing files and overflow remain unknown.
    /// `None` selects all discs; `Some(None)` selects unnumbered/zero disc positions.
    pub fn release_source_bytes(&self, id: Id, disc: Option<Option<u32>>) -> Option<u64> {
        let release = self.release(id)?;
        let mut seen = BTreeSet::new();
        let mut bytes = 0_u64;
        for id in &release.track_ids {
            let track = self.track(*id)?;
            let number = track.disc_no.filter(|number| *number > 0);
            if disc.is_some_and(|selected| selected != number) {
                continue;
            }
            if seen.insert(track.file_id) {
                bytes = bytes.checked_add(self.file(track.file_id)?.source_bytes())?;
            }
        }
        Some(bytes)
    }

    /// Count distinct discs actually present in one edition, treating unnumbered tracks as disc one.
    /// Declared totals and gaps do not invent missing media; empty/unknown editions contain no discs.
    pub fn release_disc_count(&self, id: Id) -> usize {
        self.release(id)
            .into_iter()
            .flat_map(|release| &release.track_ids)
            .filter_map(|id| self.track(*id))
            .map(|track| track.disc_no.filter(|number| *number > 0).unwrap_or(1))
            .collect::<BTreeSet<_>>()
            .len()
    }

    /// Earliest known file entry date; any unknown placement keeps an existing edition undated.
    pub fn release_added_at(&self, id: Id) -> Option<u64> {
        let release = self.release(id)?;
        let mut earliest = None;
        for id in &release.track_ids {
            let file = self.file(self.track(*id)?.file_id)?;
            let added = self
                .file_added_at
                .get(&file.path)
                .copied()
                .filter(|&at| at > 0)?;
            earliest = Some(earliest.map_or(added, |old: u64| old.min(added)));
        }
        earliest
    }

    /// Order selected releases for playback: oldest first, unknown dates last.
    /// Equal years retain the CLI folder/title tie breakers; track order is untouched.
    pub fn playback_release_order(&self, mut ids: Vec<Id>) -> Vec<Id> {
        ids.sort_by_key(|&id| {
            self.release(id).map(|release| {
                let year = release.known_year();
                (year.is_none(), year, &release.folder, &release.title)
            })
        });
        ids
    }

    /// The artist an id designates, or `None` when the id is out of range.
    pub fn artist(&self, id: Id) -> Option<&Artist> {
        by_id(&self.artists, id, |row| row.id)
    }

    /// The release an id designates, or `None` when the id is out of range.
    pub fn release(&self, id: Id) -> Option<&Release> {
        by_id(&self.releases, id, |row| row.id)
    }

    /// The canonical group an id designates, if this catalog identified it.
    pub fn release_group(&self, id: Id) -> Option<&ReleaseGroup> {
        by_id(&self.release_groups, id, |row| row.id)
    }

    /// Local release-group identity, preferring UUIDs to opaque legacy identifiers.
    pub(crate) fn local_release_group_mbid<'a>(&'a self, release: &'a Release) -> Option<&'a str> {
        self.valid_release_group_mbid(release).or_else(|| {
            self.release_group_ids(release)
                .find(|id| !id.trim().is_empty())
        })
    }

    fn release_group_ids<'a>(&'a self, release: &'a Release) -> impl Iterator<Item = &'a str> {
        release.release_group_mbid.as_deref().into_iter().chain(
            release
                .release_group_id
                .and_then(|id| self.release_group(id))
                .map(|group| group.mbid.as_str()),
        )
    }

    /// Valid local release-group UUID from the tag or the catalogue group link.
    pub fn valid_release_group_mbid<'a>(&'a self, release: &'a Release) -> Option<&'a str> {
        self.release_group_ids(release)
            .map(str::trim)
            .find(|id| crate::musicbrainz::valid_id(id))
    }

    /// The track an id designates, or `None` when the id is out of range.
    pub fn track(&self, id: Id) -> Option<&Track> {
        by_id(&self.tracks, id, |row| row.id)
    }

    /// The recorded performance an id designates, if it is in this catalog.
    pub fn recording(&self, id: Id) -> Option<&Recording> {
        by_id(&self.recordings, id, |row| row.id)
    }

    /// Valid local MusicBrainz identity for the recorded performance.
    pub(crate) fn recording_uuid(&self, id: Id) -> Option<&str> {
        self.recording(id)?
            .nonblank_mbid()
            .map(str::trim)
            .filter(|id| crate::musicbrainz::valid_id(id))
    }

    /// Every local placement of one recording, in catalog order.
    pub fn tracks_of_recording(&self, recording_id: Id) -> Vec<Id> {
        self.recording(recording_id)
            .map(|recording| recording.track_ids.clone())
            .unwrap_or_default()
    }

    /// The composition an id designates, if this catalog explicitly knows it.
    pub fn work(&self, id: Id) -> Option<&Work> {
        by_id(&self.works, id, |row| row.id)
    }

    /// Every recording explicitly known to realize this composition.
    pub fn recordings_of_work(&self, work_id: Id) -> Vec<Id> {
        self.work(work_id)
            .map(|work| work.recording_ids.clone())
            .unwrap_or_default()
    }

    /// Recordings whose external identifier or local placement matches exactly.
    pub(crate) fn exact_recordings<'a>(
        &'a self,
        query: &str,
    ) -> impl Iterator<Item = &'a Recording> {
        let path = query.strip_prefix("local:");
        self.recordings.iter().filter(move |recording| {
            recording
                .nonblank_mbid()
                .is_some_and(|id| crate::musicbrainz::same_id(id, query))
                || path.is_some_and(|path| {
                    recording.track_ids.iter().any(|&track_id| {
                        self.track(track_id).is_some_and(|track| {
                            self.file(track.file_id)
                                .is_some_and(|file| track.matches_source_key(&file.path, path))
                        })
                    })
                })
        })
    }

    /// Recordings matching an exact MusicBrainz ID, a local source reference, or a title.
    pub fn find_recordings(&self, query: &str) -> Vec<&Recording> {
        if query.starts_with("local:") {
            // Legacy identifiers and titles can also begin with `local:`.
            let exact = self.exact_recordings(query).collect::<Vec<_>>();
            if !exact.is_empty() {
                return exact;
            }
        }
        graph_named(
            &self.recordings,
            query,
            Recording::nonblank_mbid,
            |recording| (recording.title.as_str(), recording.key.as_str()),
        )
    }

    /// Works whose title or MusicBrainz identifier matches the query.
    pub fn find_works(&self, query: &str) -> Vec<&Work> {
        graph_named(
            &self.works,
            query,
            |work| Some(work.mbid.as_str()),
            |work| (work.title.as_str(), work.key.as_str()),
        )
    }

    /// Release groups whose title or MusicBrainz identifier matches.
    pub fn find_release_groups(&self, query: &str) -> Vec<&ReleaseGroup> {
        graph_named(
            &self.release_groups,
            query,
            |group| Some(group.mbid.as_str()),
            |group| (group.title.as_str(), group.key.as_str()),
        )
    }

    /// The file an id designates, or `None` when the id is out of range.
    pub fn file(&self, id: Id) -> Option<&AudioFile> {
        by_id(&self.files, id, |row| row.id)
    }

    /// Cached member metadata for an exact track inside a data image.
    pub fn image_entry(&self, track: &Track) -> Option<&crate::data_image::Entry> {
        let name = track.image_member.as_ref()?;
        self.file(track.file_id)?.data_image.as_ref()?.entry(name)
    }

    /// Borrow the selected programme's properties without copying its tag map.
    pub fn track_properties(&self, track: &Track) -> Option<&AudioProperties> {
        self.image_entry(track)
            .map(|entry| &entry.tags.properties)
            .or_else(|| self.file(track.file_id).map(|file| &file.properties))
    }

    /// Read all values for a tag on the selected programme.
    pub(crate) fn track_tag_values(&self, track: &Track, key: &str) -> &[String] {
        match self.image_entry(track) {
            Some(entry) => entry.tags.all(key),
            None => self
                .file(track.file_id)
                .and_then(|file| file.tags.get(key))
                .map_or(&[], Vec::as_slice),
        }
    }

    /// Track-level tags and properties while retaining the physical source stamp.
    pub fn file_of_track(&self, track: &Track) -> Option<std::borrow::Cow<'_, AudioFile>> {
        let file = self.file(track.file_id)?;
        let Some(entry) = self.image_entry(track) else {
            return Some(std::borrow::Cow::Borrowed(file));
        };
        Some(std::borrow::Cow::Owned(AudioFile {
            id: file.id,
            path: file.path.clone(),
            size: file.size,
            mtime: file.mtime,
            properties: entry.tags.properties.clone(),
            tags: entry.tags.fields.clone(),
            has_embedded_art: entry.tags.has_embedded_art,
            ..AudioFile::default()
        }))
    }

    /// Keep a usable year from the track's own metadata before its preferred raw date.
    pub(crate) fn track_date(&self, track: &Track) -> Option<(&str, Option<u32>)> {
        let file = self.file(track.file_id)?;
        let file_dates = |key| file.tags.get(key).map_or(&[][..], Vec::as_slice);
        let candidates: [&[String]; 4] = match self.image_entry(track) {
            Some(entry) if entry.is_cue() => [
                entry.tags.all("originaldate"),
                entry.tags.all("date"),
                file_dates("originaldate"),
                file_dates("date"),
            ],
            Some(entry) => [
                entry.tags.all("originaldate"),
                entry.tags.all("date"),
                &[],
                &[],
            ],
            None => [file_dates("originaldate"), file_dates("date"), &[], &[]],
        };
        let mut dates = candidates
            .into_iter()
            .flatten()
            .map(String::as_str)
            .filter(|value| !value.trim().is_empty())
            .map(|value| (value, text::extract_year(value)));
        let first = dates.next()?;
        if first.1.is_some() {
            return Some(first);
        }
        dates.find(|(_, year)| year.is_some()).or(Some(first))
    }

    /// The first track of a release whose ordinary audio file carries its own picture.
    ///
    /// Disc images are left out: their members share a physical file that is not
    /// a tagged audio source.
    pub fn embedded_cover_track(&self, release: &Release) -> Option<&Track> {
        release
            .track_ids
            .iter()
            .filter_map(|&id| self.track(id))
            .find(|track| {
                track.sacd.is_none()
                    && track.image_member.is_none()
                    && self
                        .file(track.file_id)
                        .is_some_and(|file| file.has_embedded_art)
            })
    }

    /// Retained cover presence, including the selected members' embedded artwork.
    pub(crate) fn release_has_cover(&self, release: &Release) -> bool {
        release
            .cover_path
            .as_deref()
            .is_some_and(|path| !path.trim().is_empty() && !path.contains('\0'))
            || release
                .track_ids
                .iter()
                .filter_map(|&id| self.track(id))
                .any(|track| {
                    self.image_entry(track).map_or_else(
                        || {
                            self.file(track.file_id)
                                .is_some_and(|file| file.has_embedded_art)
                        },
                        |entry| entry.tags.has_embedded_art,
                    )
                })
    }

    /// Every outgoing graph relationship from one entity.
    pub fn relations_from(&self, kind: EntityKind, id: Id) -> Vec<&Relation> {
        self.relations
            .iter()
            .filter(|relation| relation.source_kind == kind && relation.source_id == id)
            .collect()
    }

    /// Targets reached through one typed relationship.
    pub fn related_entities(
        &self,
        kind: EntityKind,
        id: Id,
        relation_kind: &str,
        target_kind: EntityKind,
    ) -> Vec<Id> {
        self.relations
            .iter()
            .filter(|relation| {
                relation.source_kind == kind
                    && relation.source_id == id
                    && relation.target_kind == target_kind
                    && relation.kind == relation_kind
            })
            .map(|relation| relation.target_id)
            .collect()
    }

    /// Every imported analysis that describes this file, whatever the source.
    pub fn analyses_of(
        &self,
        file: &AudioFile,
    ) -> impl Iterator<Item = &crate::analysis::FileAnalysis> {
        self.analyses.iter().filter(|a| a.path == file.path)
    }

    /// Imported analyses describing files the catalog does not hold, in full.
    ///
    /// Same population [`Catalog::pending_analyses`] counts. Kept apart
    /// because most callers only want the number — `doctor` says "N waiting"
    /// on every run — and building the list, with its own reference into
    /// every path, is a heavier answer nobody should pay for just to learn
    /// how many there are. `aede import --pending` is the caller that does
    /// want the list, to say *which* ones.
    pub fn pending_analyses_list(&self) -> Vec<&crate::analysis::FileAnalysis> {
        let known: BTreeSet<&str> = self.files.iter().map(|f| f.path.as_str()).collect();
        self.analyses
            .iter()
            .filter(|a| !known.contains(a.path.as_str()))
            .collect()
    }

    /// Imported analyses describing files the catalog does not hold.
    ///
    /// Not an error and not garbage: the usual reason is that the folder they
    /// speak of has not been scanned yet. Counting them is how the interface
    /// can say "twelve analyses are waiting for a scan" instead of losing them
    /// without a word.
    pub fn pending_analyses(&self) -> usize {
        self.pending_analyses_list().len()
    }

    /// The label an id designates, or `None` when the id is out of range.
    pub fn label(&self, id: Id) -> Option<&Label> {
        by_id(&self.labels, id, |row| row.id)
    }

    /// The genre an id designates, or `None` when the id is out of range.
    pub fn genre(&self, id: Id) -> Option<&Genre> {
        by_id(&self.genres, id, |row| row.id)
    }

    /// Total duration of the library, saturating at `u64::MAX` for oversized measures.
    pub fn total_duration_ms(&self) -> u64 {
        self.tracks
            .iter()
            .filter_map(|t| t.duration_ms)
            .fold(0, u64::saturating_add)
    }

    /// Total size on disk, saturating at `u64::MAX` for oversized measures.
    pub fn total_size(&self) -> u64 {
        self.files
            .iter()
            .map(|f| f.source_bytes())
            .fold(0, u64::saturating_add)
    }

    /// The artist's own discography: releases they are the album artist of.
    ///
    /// This is what a listener means by "their albums". A guest appearance on
    /// somebody else's record belongs in [`Catalog::guest_appearances`].
    pub fn releases_as_album_artist(&self, artist_id: Id) -> Vec<Id> {
        self.releases
            .iter()
            .filter(|r| r.album_artist_id == Some(artist_id))
            .map(|r| r.id)
            .collect()
    }

    /// Releases the artist is audible on without being the album artist:
    /// featured vocals, a guest solo, one track on a compilation.
    pub fn guest_appearances(&self, artist_id: Id) -> Vec<Id> {
        let own: BTreeSet<Id> = self
            .releases_as_album_artist(artist_id)
            .into_iter()
            .collect();
        self.releases_for(artist_id, true)
            .into_iter()
            .filter(|id| !own.contains(id))
            .collect()
    }

    /// Releases where the artist holds a credit that is not a performance.
    ///
    /// **All of them**, including the ones they also play on. Ozzy Osbourne
    /// composes most of what he sings: a figure that subtracted those would
    /// report one album where the credits count sixty-nine, and the number
    /// would be right about a set nobody asked for.
    pub fn releases_with_writing_credit(&self, artist_id: Id) -> Vec<Id> {
        self.releases_for(artist_id, false)
    }

    /// Tracks where the artist holds a credit that is not a performance.
    pub fn writing_tracks_of_artist(&self, artist_id: Id) -> Vec<Id> {
        let mut set = BTreeSet::new();
        for credit in self.credits.iter() {
            if credit.artist_id == artist_id
                && credit.entity_kind == EntityKind::Track
                && !is_performing_role(&credit.role)
            {
                set.insert(credit.entity_id);
            }
        }
        set.into_iter().collect()
    }

    /// Releases the artist wrote or produced **and is not audible on**.
    ///
    /// Not a measure of anything — a display set. It exists so the artist page
    /// can show the records that would otherwise never appear on it, without
    /// repeating the discography above. Never label it "writing": that is
    /// [`Catalog::releases_with_writing_credit`].
    pub fn releases_written_without_performing(&self, artist_id: Id) -> Vec<Id> {
        let heard: BTreeSet<Id> = self
            .releases_as_album_artist(artist_id)
            .into_iter()
            .chain(self.guest_appearances(artist_id))
            .collect();
        self.releases_for(artist_id, false)
            .into_iter()
            .filter(|id| !heard.contains(id))
            .collect()
    }

    /// Releases reached through the artist's credits, keeping either the
    /// performing roles or the writing ones.
    fn releases_for(&self, artist_id: Id, performing: bool) -> Vec<Id> {
        self.releases_of_artist_matching(artist_id, |credit| {
            matches!(credit.entity_kind, EntityKind::Track | EntityKind::Release)
                && is_performing_role(&credit.role) == performing
        })
    }

    /// Tracks the artist is audible on, without duplicates.
    pub fn performed_tracks_of_artist(&self, artist_id: Id) -> Vec<Id> {
        let mut set = BTreeSet::new();
        for credit in self.credits.iter() {
            if credit.artist_id == artist_id
                && credit.entity_kind == EntityKind::Track
                && is_performing_role(&credit.role)
            {
                set.insert(credit.entity_id);
            }
        }
        set.into_iter().collect()
    }

    /// Tracks the artist wrote or produced **and is not audible on**.
    ///
    /// The display counterpart of [`Catalog::performed_tracks_of_artist`]:
    /// together they cover every track credit without counting one twice, a
    /// track where someone both plays and composes going to the first. For
    /// "how much did this person write", use
    /// [`Catalog::writing_tracks_of_artist`].
    pub fn written_tracks_without_performing(&self, artist_id: Id) -> Vec<Id> {
        let performed: BTreeSet<Id> = self
            .performed_tracks_of_artist(artist_id)
            .into_iter()
            .collect();
        let mut set = BTreeSet::new();
        for credit in self.credits.iter() {
            if credit.artist_id == artist_id
                && credit.entity_kind == EntityKind::Track
                && !is_performing_role(&credit.role)
                && !performed.contains(&credit.entity_id)
            {
                set.insert(credit.entity_id);
            }
        }
        set.into_iter().collect()
    }

    /// Every release the artist appears on, whatever their role.
    pub fn releases_of_artist(&self, artist_id: Id) -> Vec<Id> {
        self.releases_of_artist_matching(artist_id, |credit| {
            matches!(credit.entity_kind, EntityKind::Track | EntityKind::Release)
        })
    }

    /// Releases the artist is credited on in one role, directly or through local placements.
    pub fn releases_of_artist_in_role(&self, artist_id: Id, role: &str) -> Vec<Id> {
        self.releases_of_artist_matching(artist_id, |credit| credit.role == role)
    }

    fn releases_of_artist_matching(
        &self,
        artist_id: Id,
        includes: impl Fn(&Credit) -> bool,
    ) -> Vec<Id> {
        let mut releases = BTreeSet::new();
        for credit in self
            .credits
            .iter()
            .filter(|credit| credit.artist_id == artist_id && includes(credit))
        {
            if credit.entity_kind == EntityKind::Release {
                releases.insert(credit.entity_id);
            } else {
                releases.extend(
                    self.tracks_for_credit(credit)
                        .filter_map(|id| self.track(id)?.release_id),
                );
            }
        }
        releases.into_iter().collect()
    }

    /// Tracks credited to an artist, without duplicates.
    ///
    /// A single artist may hold several roles on one track (performer **and**
    /// composer): without deduplication, every count would be inflated.
    pub fn tracks_of_artist(&self, artist_id: Id) -> Vec<Id> {
        let mut set = BTreeSet::new();
        for credit in self.credits.iter() {
            if credit.artist_id == artist_id && credit.entity_kind == EntityKind::Track {
                set.insert(credit.entity_id);
            }
        }
        set.into_iter().collect()
    }

    /// Artists credited on an entity, along with their role.
    pub fn credits_on(&self, kind: EntityKind, id: Id) -> Vec<(&Artist, &str)> {
        self.credits
            .iter()
            .filter(|c| c.entity_kind == kind && c.entity_id == id)
            .filter_map(|c| self.artist(c.artist_id).map(|a| (a, c.role.as_str())))
            .collect()
    }

    /// An artist's neighbours in the graph, from strongest link to weakest.
    pub fn neighbours_of_artist(&self, artist_id: Id) -> Vec<(&Artist, u32, &str)> {
        let mut out: Vec<(&Artist, u32, &str)> = self
            .relations
            .iter()
            .filter(|r| {
                r.source_kind == EntityKind::Artist
                    && r.source_id == artist_id
                    && r.target_kind == EntityKind::Artist
                    && r.kind == "collaborated"
            })
            .filter_map(|r| {
                self.artist(r.target_id)
                    .map(|a| (a, r.weight, r.kind.as_str()))
            })
            .collect();
        out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.name.cmp(&b.0.name)));
        out
    }

    /// Tracks on which two artists are both credited in a performing role.
    ///
    /// This is what the weight of a `collaborated` relation counts, recomputed
    /// on demand rather than stored: the `credit` table already holds the
    /// answer, and a second copy is a second thing that can fall out of step.
    pub fn tracks_in_common(&self, a: Id, b: Id) -> Vec<Id> {
        self.shared_track_previews(a, [b], usize::MAX)
            .remove(&b)
            .unwrap_or_default()
    }

    /// Preview shared performing credits in catalogue order in two credit-table passes.
    pub fn shared_track_previews(
        &self,
        artist: Id,
        neighbours: impl IntoIterator<Item = Id>,
        limit: usize,
    ) -> BTreeMap<Id, Vec<Id>> {
        let neighbours: BTreeSet<_> = neighbours.into_iter().collect();
        if neighbours.is_empty() || limit == 0 {
            return BTreeMap::new();
        }
        let performances = || {
            self.credits.iter().filter(|credit| {
                credit.entity_kind == EntityKind::Track && is_performing_role(&credit.role)
            })
        };
        let held: BTreeSet<_> = performances()
            .filter(|credit| credit.artist_id == artist)
            .map(|credit| credit.entity_id)
            .collect();
        let mut shared = BTreeMap::<_, BTreeSet<_>>::new();
        for credit in performances() {
            if neighbours.contains(&credit.artist_id) && held.contains(&credit.entity_id) {
                let tracks = shared.entry(credit.artist_id).or_default();
                tracks.insert(credit.entity_id);
                if tracks.len() > limit {
                    tracks.pop_last();
                }
            }
        }
        shared
            .into_iter()
            .map(|(artist, tracks)| (artist, tracks.into_iter().collect()))
            .collect()
    }

    /// Releases tied to this one by a relation of the given kind.
    ///
    /// Used with [`crate::model::DUPLICATE`] and [`crate::model::OTHER_EDITION`]
    /// to answer "is this album here twice, and on purpose?".
    pub fn related_releases(&self, release_id: Id, kind: &str) -> Vec<Id> {
        self.relations
            .iter()
            .filter(|r| {
                r.source_kind == EntityKind::Release
                    && r.source_id == release_id
                    && r.target_kind == EntityKind::Release
                    && r.kind == kind
            })
            .map(|r| r.target_id)
            .collect()
    }

    /// Genres attached to an entity.
    pub fn genres_of(&self, kind: EntityKind, id: Id) -> Vec<&Genre> {
        self.genre_links
            .iter()
            .filter(|g| g.entity_kind == kind && g.entity_id == id)
            .filter_map(|g| self.genre(g.genre_id))
            .collect()
    }

    /// Search across every entity, using folded names and exact MusicBrainz identities.
    pub fn search(&self, query: &str, limit: usize) -> Vec<SearchHit> {
        let query = query.trim();
        let Some(search) = text::SearchText::new(query) else {
            return Vec::new();
        };
        let needle = search.needle();
        let mut hits: Vec<SearchHit> = Vec::new();

        let rank = |key: &str| match () {
            _ if key == needle => Some(0u8),
            _ if key.starts_with(needle) => Some(1),
            _ if key.contains(needle) => Some(2),
            _ => None,
        };
        let rank_name = |name: &str, normalized: &str| {
            rank(if matches!(&search, text::SearchText::Literal(_)) {
                name.trim()
            } else {
                normalized
            })
        };
        let rank_identity = |name: &str, normalized: &str, mbid: Option<&str>| {
            if mbid.is_some_and(|id| crate::musicbrainz::same_id(id, query)) {
                Some(0)
            } else {
                rank_name(name, normalized)
            }
        };
        let mut push = |kind: EntityKind, id: Id, name: &str, score: Option<u8>, detail: String| {
            if let Some(score) = score {
                hits.push(SearchHit {
                    kind,
                    id,
                    name: name.to_string(),
                    detail,
                    score,
                });
            }
        };

        for a in &self.artists {
            let score = rank_identity(&a.name, &a.key, a.mbid.as_deref())
                .into_iter()
                .chain(
                    a.aliases
                        .iter()
                        .filter_map(|alias| rank(&search.name_key(alias))),
                )
                .min();
            push(EntityKind::Artist, a.id, &a.name, score, String::new());
        }
        for r in &self.releases {
            let detail = crate::catalog_export::album_artist_label(self, r)
                .unwrap_or("—")
                .to_owned();
            push(
                EntityKind::Release,
                r.id,
                &r.title,
                rank_identity(&r.title, &r.key, r.mbid.as_deref()),
                detail,
            );
        }
        for t in &self.tracks {
            let key = text::normalize(&t.title);
            let detail = t
                .release_id
                .and_then(|id| self.release(id))
                .map(|r| r.title.clone())
                .unwrap_or_default();
            push(
                EntityKind::Track,
                t.id,
                &t.title,
                rank_identity(&t.title, &key, t.mbid.as_deref()),
                detail,
            );
        }
        for recording in &self.recordings {
            push(
                EntityKind::Recording,
                recording.id,
                &recording.title,
                rank_identity(&recording.title, &recording.key, recording.mbid.as_deref()),
                ui_count(recording.track_ids.len(), "local placement"),
            );
        }
        for work in &self.works {
            push(
                EntityKind::Work,
                work.id,
                &work.title,
                rank_identity(&work.title, &work.key, Some(&work.mbid)),
                ui_count(work.recording_ids.len(), "recording"),
            );
        }
        for group in &self.release_groups {
            push(
                EntityKind::ReleaseGroup,
                group.id,
                &group.title,
                rank_identity(&group.title, &group.key, Some(&group.mbid)),
                ui_count(group.release_ids.len(), "local edition"),
            );
        }
        for l in &self.labels {
            push(
                EntityKind::Label,
                l.id,
                &l.name,
                rank_identity(&l.name, &l.key, l.mbid.as_deref()),
                String::new(),
            );
        }
        for genre in &self.genres {
            push(
                EntityKind::Genre,
                genre.id,
                &genre.name,
                rank_name(&genre.name, &genre.key),
                String::new(),
            );
        }

        hits.sort_by(|a, b| {
            a.score
                .cmp(&b.score)
                .then_with(|| a.kind.cmp(&b.kind))
                .then_with(|| a.name.len().cmp(&b.name.len()))
                .then_with(|| a.name.cmp(&b.name))
        });
        hits.truncate(limit);
        hits
    }

    /// Finds an artist by name, up to normalization.
    pub fn find_artist(&self, name: &str) -> Option<&Artist> {
        let search = text::SearchText::new(name)?;
        self.artists
            .iter()
            .find(|artist| artist_name_key(artist, &search) == search.needle())
    }

    /// Every artist whose name matches, exactly or failing that partially.
    ///
    /// **The rule [`Catalog::find_releases`] and [`Catalog::find_tracks`]
    /// already followed, and that this one did not.** `find_artist` matched
    /// exactly and nothing else, so every caller that wanted `osbourne` to
    /// reach Ozzy bolted a fuzzy search underneath and took its **first hit**
    /// — an arbitrary answer among several, given without a word. On a shelf
    /// holding both `Ozzy Osbourne` and `O. Osbourne` that is not a nicety:
    /// `aede artist osbourne` and `aede artist ozzy` answered about two
    /// different people, one of them with a biography and thirteen albums and
    /// the other with seven.
    ///
    /// So: exact first, and only widen when nothing was exact — the same shape,
    /// returning the same [`TitleMatch`], so a caller can say which of the two
    /// happened and refuse to arbitrate between several.
    pub fn find_artists(&self, name: &str) -> (Vec<&Artist>, TitleMatch) {
        let Some(search) = text::SearchText::new(name) else {
            return (Vec::new(), TitleMatch::Exact);
        };
        let exact: Vec<&Artist> = self
            .artists
            .iter()
            .filter(|artist| artist_name_key(artist, &search) == search.needle())
            .collect();
        if !exact.is_empty() {
            return (exact, TitleMatch::Exact);
        }
        let aliases: Vec<&Artist> = self
            .artists
            .iter()
            .filter(|artist| {
                artist
                    .aliases
                    .iter()
                    .any(|alias| search.matches_exactly(alias))
            })
            .collect();
        if !aliases.is_empty() {
            return (aliases, TitleMatch::Exact);
        }
        let partial = self
            .artists
            .iter()
            .filter(|artist| {
                artist_name_key(artist, &search).contains(search.needle())
                    || artist.aliases.iter().any(|alias| search.occurs_in(alias))
            })
            .collect();
        (partial, TitleMatch::Partial)
    }

    /// One release by MusicBrainz identity, or every title match.
    ///
    /// Same rule as [`Catalog::find_tracks`], and for the same reason: a
    /// command must not pick one answer out of several without saying so.
    /// An identifier wins before names. Unlike tracks, two matching albums are
    /// two *different* editions — a shared prefix is not an ambiguity — which
    /// is why an exact title usually ends the name search without choosing one.
    pub fn find_releases(&self, title: &str) -> (Vec<&Release>, TitleMatch) {
        let identified: Vec<&Release> = self
            .releases
            .iter()
            .filter(|release| {
                release
                    .mbid
                    .as_deref()
                    .is_some_and(|id| crate::musicbrainz::same_id(id, title))
            })
            .collect();
        if !identified.is_empty() {
            return (identified, TitleMatch::Exact);
        }
        let title = title.trim();
        if title.is_empty() {
            return (Vec::new(), TitleMatch::Exact);
        }
        let key = text::normalize(title);
        if key.is_empty() {
            let exact = self
                .releases
                .iter()
                .filter(|r| r.title.trim() == title)
                .collect();
            return (exact, TitleMatch::Exact);
        }
        let exact: Vec<&Release> = self.releases.iter().filter(|r| r.key == key).collect();
        if !exact.is_empty() {
            return (exact, TitleMatch::Exact);
        }
        let partial = self
            .releases
            .iter()
            .filter(|r| r.key.contains(&key))
            .collect();
        (partial, TitleMatch::Partial)
    }

    /// Every track carrying this title, up to normalization.
    ///
    /// A title is not an identifier: the same one legitimately comes back on
    /// the album, on a single and on a live record, and those are different
    /// recordings. All of them are returned, in catalog order.
    ///
    /// Exact matches win. Only when there is none does the search widen to the
    /// titles containing the text, so that a half-remembered title still leads
    /// somewhere; [`TitleMatch`] says which of the two happened.
    pub fn find_tracks(&self, title: &str) -> (Vec<&Track>, TitleMatch) {
        let title = title.trim();
        if title.is_empty() {
            return (Vec::new(), TitleMatch::Exact);
        }
        let key = text::normalize(title);
        if key.is_empty() {
            let exact = self
                .tracks
                .iter()
                .filter(|t| t.title.trim() == title)
                .collect();
            return (exact, TitleMatch::Exact);
        }
        let exact: Vec<&Track> = self
            .tracks
            .iter()
            .filter(|t| text::normalize(&t.title) == key)
            .collect();
        if !exact.is_empty() {
            return (exact, TitleMatch::Exact);
        }
        let partial = self
            .tracks
            .iter()
            .filter(|t| text::normalize(&t.title).contains(&key))
            .collect();
        (partial, TitleMatch::Partial)
    }

    /// Every genre whose name matches, exactly or failing that partially.
    ///
    /// Same rule as [`Catalog::find_releases`]: "metal" must reach the genre
    /// spelled exactly that way without hiding "Black Metal" and "Doom Metal"
    /// when there is no exact one.
    pub fn find_genres(&self, name: &str) -> (Vec<&Genre>, TitleMatch) {
        let name = name.trim();
        if name.is_empty() {
            return (Vec::new(), TitleMatch::Exact);
        }
        let key = text::normalize(name);
        if key.is_empty() {
            return (
                self.genres
                    .iter()
                    .filter(|g| g.name.trim() == name)
                    .collect(),
                TitleMatch::Exact,
            );
        }
        let exact: Vec<&Genre> = self.genres.iter().filter(|g| g.key == key).collect();
        if !exact.is_empty() {
            return (exact, TitleMatch::Exact);
        }
        (
            self.genres
                .iter()
                .filter(|g| g.key.contains(&key))
                .collect(),
            TitleMatch::Partial,
        )
    }

    /// Every label whose name matches, exactly or failing that partially.
    pub fn find_labels(&self, name: &str) -> (Vec<&Label>, TitleMatch) {
        let name = name.trim();
        if name.is_empty() {
            return (Vec::new(), TitleMatch::Exact);
        }
        let key = text::normalize(name);
        if key.is_empty() {
            return (
                self.labels
                    .iter()
                    .filter(|l| l.name.trim() == name)
                    .collect(),
                TitleMatch::Exact,
            );
        }
        let exact: Vec<&Label> = self.labels.iter().filter(|l| l.key == key).collect();
        if !exact.is_empty() {
            return (exact, TitleMatch::Exact);
        }
        (
            self.labels
                .iter()
                .filter(|l| l.key.contains(&key))
                .collect(),
            TitleMatch::Partial,
        )
    }

    /// Tracks carrying a genre, directly or through their release.
    ///
    /// A genre attached to an album is a genre of every track on it: tags put
    /// it in either place, and a listener does not think of the difference.
    pub fn tracks_of_genre(&self, genre_id: Id) -> Vec<Id> {
        self.genre_links
            .iter()
            .filter(|link| link.genre_id == genre_id)
            .flat_map(|link| self.genre_track_members(link).iter().copied())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    /// The placements to which one genre assertion applies, without allocating.
    pub(crate) fn genre_track_members<'a>(&'a self, link: &'a GenreLink) -> &'a [Id] {
        match link.entity_kind {
            EntityKind::Track => std::slice::from_ref(&link.entity_id),
            EntityKind::Release => self
                .release(link.entity_id)
                .map(|release| release.track_ids.as_slice())
                .unwrap_or_default(),
            _ => &[],
        }
    }

    /// Releases holding at least one track of a genre, or carrying it whole.
    pub fn releases_of_genre(&self, genre_id: Id) -> Vec<Id> {
        let tracks: BTreeSet<Id> = self.tracks_of_genre(genre_id).into_iter().collect();
        let mut releases: BTreeSet<Id> = self
            .genre_links
            .iter()
            .filter(|link| link.genre_id == genre_id && link.entity_kind == EntityKind::Release)
            .filter_map(|link| self.release(link.entity_id).map(|release| release.id))
            .collect();
        for track in self.tracks.iter().filter(|t| tracks.contains(&t.id)) {
            if let Some(id) = track.release_id {
                releases.insert(id);
            }
        }
        releases.into_iter().collect()
    }

    /// Distinct tracks published under a label, in release and track order.
    pub fn tracks_of_label(&self, label_id: Id) -> Vec<Id> {
        let mut seen = BTreeSet::new();
        self.releases
            .iter()
            .filter(|r| r.label_ids.contains(&label_id))
            .flat_map(|r| r.track_ids.iter().copied())
            .filter(|&id| seen.insert(id))
            .collect()
    }

    /// Releases published under a label.
    pub fn releases_of_label(&self, label_id: Id) -> Vec<Id> {
        self.releases
            .iter()
            .filter(|r| r.label_ids.contains(&label_id))
            .map(|r| r.id)
            .collect()
    }

    /// Everyone credited in a role, with how many credits each holds.
    ///
    /// This is the inverse of the artist page: that one answers "what did this
    /// person do", this one answers "who does this in my library". The whole
    /// point of storing roles rather than a bare artist column is that the
    /// question can be asked in both directions.
    ///
    /// Sorted by number of credits, then by sort name, so the answer is stable
    /// and the most present come first.
    pub fn artists_in_role(&self, role: &str) -> Vec<(Id, usize)> {
        let mut counts: BTreeMap<Id, usize> = BTreeMap::new();
        for credit in self.credits.iter().filter(|c| c.role == role) {
            *counts.entry(credit.artist_id).or_insert(0) += 1;
        }
        let mut rows: Vec<(Id, usize)> = counts.into_iter().collect();
        rows.sort_by(|a, b| {
            b.1.cmp(&a.1).then_with(|| {
                self.artist(a.0)
                    .map(|x| x.sort_name.as_str())
                    .cmp(&self.artist(b.0).map(|x| x.sort_name.as_str()))
            })
        });
        rows
    }

    /// Tracks on which an artist holds one particular role.
    ///
    /// The other direction of [`Catalog::artists_in_role`], one person at a
    /// time: not "who produces here" but "what did this person produce". The
    /// artist page separates performing from writing; this goes one step
    /// finer, down to the single role.
    ///
    /// `album` is credited on the **release**, not on its tracks, so asking
    /// for it yields every track of the releases they sign — otherwise the
    /// answer would be empty for the one role every album artist holds.
    /// Recording and work credits follow their local placements.
    pub fn tracks_of_artist_in_role(&self, artist_id: Id, role: &str) -> Vec<Id> {
        self.credits
            .iter()
            .filter(|c| c.artist_id == artist_id && c.role == role)
            .flat_map(|credit| self.tracks_for_credit(credit))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    /// Local track placements covered by a track, edition, recording or work credit.
    pub fn tracks_for_credit<'a>(&'a self, credit: &'a Credit) -> impl Iterator<Item = Id> + 'a {
        let direct = match credit.entity_kind {
            EntityKind::Track => std::slice::from_ref(&credit.entity_id),
            EntityKind::Release => self
                .release(credit.entity_id)
                .map(|release| release.track_ids.as_slice())
                .unwrap_or_default(),
            EntityKind::Recording => self
                .recording(credit.entity_id)
                .map(|recording| recording.track_ids.as_slice())
                .unwrap_or_default(),
            _ => &[],
        };
        let work = (credit.entity_kind == EntityKind::Work)
            .then(|| self.work(credit.entity_id))
            .flatten();
        direct.iter().copied().chain(
            work.into_iter()
                .flat_map(|work| &work.recording_ids)
                .filter_map(|&id| self.recording(id))
                .flat_map(|recording| recording.track_ids.iter().copied()),
        )
    }

    /// The roles one artist holds, with how many credits each.
    ///
    /// What makes an empty answer readable: told that nobody is credited a
    /// given way, the user has to be able to see what this person *is*
    /// credited as.
    pub fn roles_of_artist(&self, artist_id: Id) -> Vec<(&str, usize)> {
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for credit in self.credits.iter().filter(|c| c.artist_id == artist_id) {
            *counts.entry(credit.role.as_str()).or_insert(0) += 1;
        }
        let mut rows: Vec<(&str, usize)> = counts.into_iter().collect();
        rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
        rows
    }

    /// Every role actually used in this catalog, in the order they are shown.
    ///
    /// Read from the credits rather than from a fixed list: a role that came
    /// from a tag nobody anticipated is still a role, and it must be offerable.
    pub fn roles_in_use(&self) -> Vec<&str> {
        let mut roles: BTreeSet<&str> = BTreeSet::new();
        for credit in &self.credits {
            roles.insert(credit.role.as_str());
        }
        roles.into_iter().collect()
    }

    /// Tracks whose selected audio carries a comment containing this text.
    ///
    /// The comment is free text from the raw tags of the audio file or image member.
    /// Matching is done on the normalized form, so accents and case are no
    /// obstacle — a comment is prose, and prose is typed carelessly.
    pub fn tracks_with_comment(&self, text: &str) -> Vec<Id> {
        self.matching_comments(text)
            .into_iter()
            .map(|(track, _)| track)
            .collect()
    }

    /// Find each matching track once, with its first comment value that matches.
    pub fn matching_comments(&self, text: &str) -> Vec<(Id, &str)> {
        let Some(search) = text::SearchText::new(text) else {
            return Vec::new();
        };
        self.tracks
            .iter()
            .filter_map(|track| {
                self.comments_of_track(track.id)
                    .iter()
                    .find(|comment| search.occurs_in(comment))
                    .map(|comment| (track.id, comment.as_str()))
            })
            .collect()
    }

    /// The words of a track: the tag that carries them, or the `.lrc` beside
    /// the file.
    ///
    /// **The one place that decides which of the two wins.** The tag is
    /// preferred, and costs nothing since raw tags are in the catalog; the
    /// sidecar is opened only when the tag holds none, and only for the tracks
    /// that have one. Three callers ask this question — the track page, the
    /// `lyrics:` field of the grammar, `search --lyrics` — and three answers
    /// that could disagree about precedence is two too many.
    pub fn lyrics_of_track(&self, track_id: Id) -> Option<crate::lyrics::Lyrics> {
        let track = self.track(track_id)?;
        if track.sacd.is_some() || track.image_member.is_some() && self.image_entry(track).is_none()
        {
            return None;
        }
        let file = self.file_of_track(track)?;
        file.first_tag("lyrics")
            .and_then(|text| crate::lyrics::from_tag(&file.path, text))
            .filter(crate::lyrics::Lyrics::has_words)
            .or_else(|| {
                crate::lyrics::read(std::path::Path::new(file.lyrics_path.as_ref()?))
                    .filter(crate::lyrics::Lyrics::has_words)
            })
    }

    /// The tracks whose words carry this text, with the line that carries it.
    ///
    /// The **line**, not the song: a table cell holding four hundred lines is a
    /// table nobody can read, and what somebody searching for "all aboard"
    /// wants to see is the line they half-remembered, in the shape they
    /// half-remembered it.
    pub fn tracks_with_lyric(&self, text: &str) -> Vec<(Id, String)> {
        let Some(search) = text::SearchText::new(text) else {
            return Vec::new();
        };
        self.tracks
            .iter()
            .filter_map(|track| {
                let lyrics = self.lyrics_of_track(track.id)?;
                let line = lyrics
                    .lines
                    .iter()
                    .find(|line| search.occurs_in(&line.text))?;
                Some((track.id, line.text.clone()))
            })
            .collect()
    }

    /// The first comment stored for a track's selected audio, when there is one.
    pub fn comment_of_track(&self, track_id: Id) -> Option<&str> {
        self.comments_of_track(track_id).first().map(String::as_str)
    }

    pub(crate) fn comments_of_track(&self, track_id: Id) -> &[String] {
        let Some(track) = self.track(track_id) else {
            return &[];
        };
        self.track_tag_values(track, "comment")
    }
}

fn artist_name_key<'a>(artist: &'a Artist, search: &text::SearchText<'_>) -> &'a str {
    match search {
        text::SearchText::Folded(_) => &artist.key,
        text::SearchText::Literal(_) => artist.name.trim(),
    }
}

fn graph_named<'a, T>(
    rows: &'a [T],
    query: &str,
    mbid: impl Fn(&T) -> Option<&str>,
    name: impl Fn(&T) -> (&str, &str),
) -> Vec<&'a T> {
    let identified: Vec<_> = rows
        .iter()
        .filter(|row| mbid(row).is_some_and(|id| crate::musicbrainz::same_id(id, query)))
        .collect();
    if !identified.is_empty() {
        return identified;
    }
    let query = query.trim();
    if query.is_empty() {
        return Vec::new();
    }
    let wanted = text::normalize(query);
    rows.iter()
        .filter(|row| {
            let (title, key) = name(row);
            if wanted.is_empty() {
                title.trim() == query
            } else {
                key.contains(&wanted)
            }
        })
        .collect()
}

fn ui_count(count: usize, noun: &str) -> String {
    format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
}

/// How [`Catalog::find_tracks`] reached its results.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TitleMatch {
    /// The titles are the given one, up to normalization.
    Exact,
    /// No title matched, so the ones containing the text were returned.
    Partial,
}

/// One answer returned by [`Catalog::search`], ready to be shown and followed.
#[derive(Debug, Clone)]
pub struct SearchHit {
    /// Table the hit lives in, which tells the caller where to navigate.
    pub kind: EntityKind,
    /// Identifier within that table.
    pub id: Id,
    /// Display form, unnormalized, as it should appear on screen.
    pub name: String,
    /// Context shown next to the name (album artist, track's album…).
    pub detail: String,
    score: u8,
}

#[cfg(test)]
#[path = "query_tests.rs"]
mod tests;
