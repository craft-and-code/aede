//! What the user writes: favourites, ratings, notes, tags, listening history.
//!
//! This is the only data in the program that cannot be recovered. Lose the
//! catalog and a scan rebuilds it in a minute; lose this and it is gone. Two
//! consequences run through the whole module.
//!
//! **It lives in its own file**, never in the catalog. The catalog is derived
//! from the disk and written whole; a rating that changes on a keystroke has no
//! business rewriting a library.
//!
//! **It is never keyed by a catalog identifier.** Those are positions in a
//! vector that every scan renumbers — the lesson the imported analyses already
//! taught, at the cost of a rewrite. A [`EntityRef`] names a thing the way the
//! thing names itself, and an annotation whose target is missing is **kept
//! waiting, never dropped**: a folder renamed between two scans must not cost
//! anybody a note they wrote.
//!
//! Favourites, ratings, notes and tags look like four features and are one:
//! something a person said about an entity. One record per target, so copying
//! everything said about one album onto another is a record copy rather than a
//! loop over four kinds.

use std::collections::{BTreeMap, BTreeSet};

use crate::model::{Catalog, EntityKind, Id, Release};
use crate::text;
pub use aede_annotations::{Change, Edit, labels_of};

#[path = "user_waiting.rs"]
mod waiting;
pub use waiting::{WaitingReference, waiting_references};

#[path = "user_album_selection.rs"]
mod album_selection;
pub use album_selection::AlbumSelection;
#[path = "user_album_dsp.rs"]
mod album_dsp;
#[path = "user_preferred_editions.rs"]
pub mod preferred_editions;
pub use aede_audio::playback::AlbumProfile;
pub use album_dsp::{AlbumDspBindings, album_dsp_revision};

#[path = "user_collections.rs"]
mod collections;
/// Bounded, idempotent client-declared external listening and durable per-key totals.
#[path = "user_external.rs"]
pub mod external;
#[path = "user_history.rs"]
mod history;
#[path = "user_listening_buckets.rs"]
mod listening_buckets;
#[path = "user_listening_totals.rs"]
mod listening_totals;
pub use collections::valid_collection_id;
pub use external::{ExternalListen, ExternalTotal};
pub use listening_buckets::{
    INTERVAL as NATIVE_BUCKET_INTERVAL, LIMIT as NATIVE_BUCKET_LIMIT, NativeBucket, NativeCoverage,
};
#[path = "user_identity.rs"]
mod identity;
/// Optional per-owner SQLite storage and explicit format switches.
#[path = "user_sqlite.rs"]
pub mod sqlite;
pub(crate) use identity::{ReferenceIndex, legacy_release_parent_key, personal_targets};
#[path = "user_preferences.rs"]
mod preferences;
pub use preferences::{ClientPreference, valid_preference};
#[path = "user_playback.rs"]
mod playback;
#[path = "user_playlists.rs"]
mod playlists;
#[path = "user_queue.rs"]
mod queue;
#[path = "user_relink.rs"]
mod relink;
pub use identity::{Attachment, TrackIdentity, reconcile, reconcile_import};
pub(crate) use identity::{playback_relocation_candidates, reconcile_played_tracks};
pub use playback::{
    PLAYBACK_ENTRY_LIMIT, PLAYBACK_PROFILE_LIMIT, PLAYBACK_STATE_LIMIT, PlaybackEntry,
    PlaybackSettings, PlaybackSource, PlaybackState, valid_playback_profile,
};
pub use playlists::{
    PLAYLIST_LIMIT, PLAYLIST_OWNER_LIMIT, PLAYLIST_TRACK_LIMIT, Playlist, Scrobble,
};
pub use queue::{CLIENT_QUEUE_LIMIT, CLIENT_QUEUE_TRACK_LIMIT, ClientQueue};
pub use relink::{Relink, RelinkSummary};

/// Version of the user file on disk, independent of the catalog's.
///
/// The two change for different reasons and at different times, so they are
/// counted separately. Reading a newer file must fail loudly rather than lose
/// what it did not understand.
pub const USER_FORMAT_VERSION: u32 = 5;

/// Name of the user file inside the data folder.
pub const USER_FILE: &str = "user.json";

/// Whose opinion it is.
///
/// Every personal table is scoped by a stable owner from its first version.
/// Account sessions use immutable account IDs; the CLI and first administrator
/// retain [`LOCAL_USER`]. A mutable login name is never a personal owner.
pub type UserRef = String;

/// The owner of a library nobody has named yet.
pub const LOCAL_USER: &str = aede_accounts::LOCAL_OWNER;

/// What separates the three parts of a release key.
pub const RELEASE_KEY_SEPARATOR: char = '|';

/// Split a release key after its artist and normalized title. The folder can itself contain `|`.
pub(crate) fn split_release_key(key: &str) -> Option<(&str, &str)> {
    let (separator, _) = key.match_indices(RELEASE_KEY_SEPARATOR).nth(1)?;
    Some((
        &key[..separator],
        &key[separator + RELEASE_KEY_SEPARATOR.len_utf8()..],
    ))
}

fn release_artist_key<'a>(catalog: &'a Catalog, release: &Release) -> &'a str {
    release
        .album_artist_id
        .and_then(|id| catalog.artist(id))
        .map_or("", |artist| artist.key.as_str())
}

fn release_key(artist: &str, title: &str, folder: &str) -> String {
    format!("{artist}{RELEASE_KEY_SEPARATOR}{title}{RELEASE_KEY_SEPARATOR}{folder}")
}

fn symbolic_release_key(artist: &str, release: &Release) -> String {
    // Normalized titles never start with either marker. Encoding keeps the
    // literal title from introducing a separator or control character.
    const HEX: &[u8] = b"0123456789abcdef";
    let mut title = String::from(if release.is_compilation { "~" } else { "!" });
    for byte in release.title.trim().bytes() {
        title.push(char::from(HEX[usize::from(byte >> 4)]));
        title.push(char::from(HEX[usize::from(byte & 15)]));
    }
    release_key(artist, &title, &release.folder)
}

pub(crate) fn retained_symbolic_release_refs(previous: &Catalog) -> BTreeSet<String> {
    if let Some(retained) = &previous.legacy_symbolic_releases {
        return retained.clone();
    }

    // An old empty-title reference identified the first displayed release
    // for this artist and folder. Reserve it for that title across rescans.
    let mut seen = BTreeSet::new();
    previous
        .releases
        .iter()
        .filter(|release| text::normalize(&release.title).is_empty())
        .filter_map(|release| {
            let artist = release_artist_key(previous, release);
            seen.insert((artist, release.folder.as_str()))
                .then(|| symbolic_release_key(artist, release))
        })
        .collect()
}

/// A stable way to name an entity, independent of any scan.
///
/// The key is what the thing calls itself rather than where it currently sits:
/// a path for a track, the release key for an album, the normalized name for
/// name-based entities. Recordings, works and release groups use an explicit
/// MusicBrainz identifier when the catalog has one. Source-only artists and
/// canonical credit exclusions may also use `mbid:<identifier>`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct EntityRef {
    /// Which kind of thing is named.
    pub kind: EntityKind,
    /// Its stable key, in the spelling [`EntityRef`] builds.
    pub key: String,
}

impl EntityRef {
    /// Builds a reference by hand, for a key already in the right shape.
    pub fn new(kind: EntityKind, key: impl Into<String>) -> EntityRef {
        EntityRef {
            kind,
            key: key.into(),
        }
    }

    /// How the reference is written in one token: `track:/music/a.flac`.
    ///
    /// The kind comes first and the key may itself contain colons — a path
    /// does — so the split is on the **first** one only.
    pub fn to_token(&self) -> String {
        format!("{}:{}", self.kind.as_str(), self.key)
    }

    /// Reads back what [`EntityRef::to_token`] wrote.
    pub fn parse_token(text: &str) -> Option<EntityRef> {
        let (kind, key) = text.split_once(':')?;
        Some(EntityRef {
            kind: EntityKind::parse_kind(kind)?,
            key: key.to_string(),
        })
    }

    /// The reference naming an entity of a catalog, if that entity exists.
    pub fn of(catalog: &Catalog, kind: EntityKind, id: Id) -> Option<EntityRef> {
        let key = match kind {
            // The path is what the file calls itself, and it survives every
            // rescan that leaves the file where it is.
            EntityKind::Track => catalog
                .track(id)
                .and_then(|t| catalog.file(t.file_id).map(|f| t.source_key(&f.path)))?,
            // The same three parts the release is built on, so a release
            // recognised as itself by a scan is recognised here too.
            EntityKind::Release => {
                let release = catalog.release(id)?;
                let artist = release_artist_key(catalog, release);
                let title = text::normalize(&release.title);
                if title.is_empty()
                    && let Some(retained) = &catalog.legacy_symbolic_releases
                {
                    let symbolic = symbolic_release_key(artist, release);
                    if !retained.contains(&symbolic) {
                        return Some(EntityRef::new(kind, symbolic));
                    }
                }
                release_key(artist, &title, &release.folder)
            }
            EntityKind::Artist => catalog.artist(id).map(|a| a.key.clone())?,
            EntityKind::Recording => {
                return Self::recording_with(catalog, id, |reference| reference.resolve(catalog));
            }
            EntityKind::Work => catalog.work(id).map(|w| w.mbid.clone())?,
            EntityKind::ReleaseGroup => catalog.release_group(id).map(|g| g.mbid.clone())?,
            EntityKind::Label => catalog.label(id).map(|l| l.key.clone())?,
            EntityKind::Genre => catalog.genre(id)?.key.clone(),
        };
        Some(EntityRef { kind, key })
    }

    pub(crate) fn recording_with(
        catalog: &Catalog,
        id: Id,
        resolve: impl Fn(&Self) -> Option<Id>,
    ) -> Option<Self> {
        let recording = catalog.recording(id)?;
        let identified = recording
            .nonblank_mbid()
            .map(|mbid| Self::new(EntityKind::Recording, mbid));
        identified
            .into_iter()
            .chain(recording.track_ids.iter().filter_map(|&track| {
                let track = catalog.track(track)?;
                let file = catalog.file(track.file_id)?;
                Some(Self::new(
                    EntityKind::Recording,
                    format!("local:{}", track.source_key(&file.path)),
                ))
            }))
            .find(|reference| resolve(reference) == Some(id))
    }

    /// The entity a reference names in this catalog, if it holds one.
    pub fn resolve(&self, catalog: &Catalog) -> Option<Id> {
        match self.kind {
            EntityKind::Track => catalog
                .tracks
                .iter()
                .find(|t| {
                    catalog
                        .file(t.file_id)
                        .is_some_and(|f| t.matches_source_key(&f.path, &self.key))
                })
                .map(|t| t.id),
            EntityKind::Release => identity::resolve_release(self, catalog),
            EntityKind::Artist => catalog
                .artists
                .iter()
                .find(|a| a.key == self.key)
                .map(|artist| artist.id)
                .or_else(|| {
                    let mbid = self.key.strip_prefix("mbid:")?;
                    unique_reference(catalog.artists.iter().filter_map(|artist| {
                        artist
                            .mbid
                            .as_deref()
                            .is_some_and(|id| crate::musicbrainz::same_id(id, mbid))
                            .then_some(artist.id)
                    }))
                }),
            EntityKind::Recording => unique_reference(
                catalog
                    .exact_recordings(&self.key)
                    .map(|recording| recording.id),
            ),
            EntityKind::Work => unique_reference(catalog.works.iter().filter_map(|work| {
                crate::musicbrainz::same_id(&work.mbid, &self.key).then_some(work.id)
            })),
            EntityKind::ReleaseGroup => {
                unique_reference(catalog.release_groups.iter().filter_map(|group| {
                    crate::musicbrainz::same_id(&group.mbid, &self.key).then_some(group.id)
                }))
            }
            EntityKind::Label => catalog
                .labels
                .iter()
                .find(|l| l.key == self.key)
                .map(|l| l.id),
            EntityKind::Genre => catalog
                .genres
                .iter()
                .find(|g| g.key == self.key)
                .map(|g| g.id),
        }
    }

    /// How the thing is called on screen, or the key when it is gone.
    pub fn display_name(&self, catalog: &Catalog) -> String {
        let named = self.resolve(catalog).and_then(|id| match self.kind {
            EntityKind::Track => catalog.track(id).map(|t| t.title.clone()),
            EntityKind::Release => catalog.release(id).map(|r| r.title.clone()),
            EntityKind::Artist => catalog.artist(id).map(|a| a.name.clone()),
            EntityKind::Recording => catalog.recording(id).map(|r| r.title.clone()),
            EntityKind::Work => catalog.work(id).map(|w| w.title.clone()),
            EntityKind::ReleaseGroup => catalog.release_group(id).map(|g| g.title.clone()),
            EntityKind::Label => catalog.label(id).map(|l| l.name.clone()),
            EntityKind::Genre => catalog.genre(id).map(|g| g.name.clone()),
        });
        named.unwrap_or_else(|| match self.kind {
            // A path is unreadable in a column; its file name is not.
            EntityKind::Track => text::file_name(&self.key).to_string(),
            _ => self.key.clone(),
        })
    }
}

fn unique_reference(mut matches: impl Iterator<Item = Id>) -> Option<Id> {
    let id = matches.next()?;
    matches.next().is_none().then_some(id)
}

enum RelationAnnotationMatch {
    Absent,
    Unique(usize),
    Ambiguous,
}

pub(crate) fn same_annotation_relation(
    catalog: &Catalog,
    held: &crate::graph::RelationRef,
    current: &crate::graph::RelationRef,
) -> bool {
    held == current
        || (current.kind.starts_with("credit:")
            && crate::graph::same_credit_relation(catalog, held, current))
}

/// Everything one person said about one entity.
///
/// One record per target rather than one per fact: a favourite, a rating, a
/// note and a set of tags are four ways of having an opinion, not four
/// features, and keeping them together is what makes copying what was said
/// about an album onto another album a single operation.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Annotation {
    /// Whose opinion it is.
    pub owner: UserRef,
    /// What it is about.
    pub target: EntityRef,
    /// A favourite.
    pub loved: bool,
    /// Omit this track from implicit album selections; explicit track play remains allowed.
    pub album_hidden: bool,
    /// Adjacent clip IDs omitted from implicit playback of this exact release.
    pub excluded_videos: BTreeSet<String>,
    /// Prefer this local edition for implicit album playback within its explicit release group.
    pub preferred_edition: bool,
    /// Personal EQ/gain correction for this release only.
    pub album_dsp: Option<std::sync::Arc<AlbumProfile>>,
    /// One to five stars, or nothing said.
    pub rating: Option<u8>,
    /// Free text, as long as the user cares to make it.
    pub note: Option<String>,
    /// Free labels: "to rip again", "vinyl", "for the car".
    pub tags: BTreeSet<String>,
    /// When it was first written (Unix epoch, seconds).
    pub created_at: u64,
    /// When it was last touched.
    pub updated_at: u64,
}

/// Validate a server-issued adjacent video identity without accepting filesystem paths.
pub fn valid_video_id(id: &str) -> bool {
    id.len() == 16
        && id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

impl Default for EntityRef {
    fn default() -> EntityRef {
        EntityRef {
            kind: EntityKind::Track,
            key: String::new(),
        }
    }
}

impl Annotation {
    /// Apply a common personal edit without touching playback or release preferences.
    pub fn edit(&mut self, edit: Edit<'_>, now: u64) -> Result<Change, &'static str> {
        let change = aede_annotations::Fields {
            loved: &mut self.loved,
            rating: &mut self.rating,
            note: &mut self.note,
            tags: &mut self.tags,
        }
        .apply(edit)?;
        if change.changed {
            self.mark_updated(now);
        }
        Ok(change)
    }

    /// Stamp an edit without letting a backward clock make older imports newer.
    pub fn mark_updated(&mut self, now: u64) {
        self.updated_at = aede_annotations::updated_at(self.created_at, self.updated_at, now);
    }

    /// `true` when the record says nothing at all and can be dropped.
    ///
    /// Removing the last thing said about an album must remove the record, not
    /// leave an empty one that a listing would then have to filter out — and
    /// that an export would carry for ever.
    pub fn is_empty(&self) -> bool {
        !self.album_hidden
            && self.excluded_videos.is_empty()
            && !self.preferred_edition
            && self.album_dsp.is_none()
            && aede_annotations::is_empty(self.loved, self.rating, self.note.as_deref(), &self.tags)
    }
}

/// A personal note and free-form labels attached to one relationship.
///
/// Relations are not entities: the opinion belongs to the edge itself, not to
/// either endpoint. Keeping it in the user layer also preserves the invariant
/// that the shared catalog contains facts while each person's notes remain
/// private.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelationAnnotation {
    /// Whose opinion it is.
    pub owner: UserRef,
    /// Stable relationship being described.
    pub relation: crate::graph::RelationRef,
    /// Free text about this exact relationship.
    pub note: Option<String>,
    /// Personal labels such as `dubious`, `favourite collaboration`…
    pub tags: BTreeSet<String>,
    /// When the annotation was first written.
    pub created_at: u64,
    /// When it was last changed.
    pub updated_at: u64,
}

impl RelationAnnotation {
    /// Stamp an edit without letting a backward clock make older imports newer.
    pub fn mark_updated(&mut self, now: u64) {
        self.updated_at = self.updated_at.max(self.created_at).max(now);
    }

    /// Whether the annotation says nothing and can be removed.
    pub fn is_empty(&self) -> bool {
        self.note
            .as_deref()
            .is_none_or(|note| note.trim().is_empty())
            && self.tags.is_empty()
    }
}

/// One listening event.
///
/// An annotation is a statement; a play is an event, and events accumulate.
#[derive(Debug, Clone, PartialEq)]
pub struct Play {
    /// Who listened.
    pub owner: UserRef,
    /// What was played.
    pub track: EntityRef,
    /// When it started (Unix epoch, seconds).
    pub at: u64,
    /// How much of it was actually heard.
    pub ms_played: u64,
    /// Last consumed source position, independent of elapsed listening and unknown for legacy visits.
    pub position_ms: Option<u64>,
    /// Whether it played to the end.
    ///
    /// A track skipped after eight seconds is evidence *against* it, and a
    /// history that cannot tell a skip from a listen measures the wrong thing.
    pub completed: bool,
}

/// How often one person played one track, for as long as the library lasts.
///
/// Deliberately not derived from the log: the log is bounded so that the file
/// stays small, and "what have I never heard" cannot be answered from a
/// truncated one. The bounded events and all-time totals answer different
/// questions without implying a history-weighted shuffle policy.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlayCount {
    /// Whose count it is.
    pub owner: UserRef,
    /// Which track.
    pub track: EntityRef,
    /// All-time native listens and client-declared scrobbles combined.
    pub count: u32,
    /// All-time completed Play events; duration-less scrobbles never increment this.
    pub completed_count: u32,
    /// Known native heard milliseconds, a lower bound when native_count is unknown.
    pub native_ms: Option<u64>,
    /// Native-event count only when its entire duration history is known; legacy is unknown.
    pub native_count: Option<u32>,
    /// When it was last played.
    pub last_played: u64,
}

/// A query saved under a name: a smart collection.
///
/// It holds the expression rather than the result, so it answers with what the
/// library holds *now* — which is the whole difference between a smart
/// collection and a playlist. And since running one produces a selection, and a
/// selection is what `--csv`, `--m3u` and M3's queue consume, a saved query is
/// playable the day it is written, with nothing built for it.
#[derive(Debug, Clone, PartialEq)]
pub struct Collection {
    /// Opaque persistent identity, retained across name and rule edits.
    pub id: String,
    /// Whose collection it is.
    pub owner: UserRef,
    /// What it is called, as typed.
    pub name: String,
    /// The expression, kept as written rather than as parsed: a grammar that
    /// gains a field must not silently change what an old collection means.
    pub expression: String,
    /// Whether the owner has marked this collection itself as a favourite.
    pub favourite: bool,
    /// When it was first saved.
    pub created_at: u64,
    /// When it was last changed.
    pub updated_at: u64,
}

/// Events kept per owner in each native-play or scrobble journal before that
/// owner's oldest events are forgotten.
///
/// The log answers "what did I listen to last night"; the counters answer
/// everything that needs all of history. Bounding the first keeps the file
/// small without costing the second anything.
pub use aede_history::HISTORY_LIMIT;
/// Global journal capacity, independent of per-owner retention. Publication
/// refuses this bound rather than evicting another owner's records.
pub const HISTORY_STORE_LIMIT: usize = HISTORY_LIMIT * aede_accounts::MAX_ACCOUNTS;
/// Maximum UTF-8 bytes read from or published to the personal store.
pub const USER_MAX_BYTES: usize = 64 * 1024 * 1024;

/// A record the user has taken off a report, and why that is allowed.
///
/// **The one thing in this file that is not keyed on an entity of the
/// catalog.** Everything else here describes something the library holds; this
/// describes something it deliberately does *not*. `aede missing` lists albums a
/// source credits to an artist and the shelf lacks, and sometimes the source is
/// simply wrong about what an album is — a demo, a compilation and a single all
/// arrive typed `Album` until somebody says otherwise on MusicBrainz.
///
/// Aède will not overrule a source: the whole attributed layer exists so that
/// what somebody else said stays what they said, correctable only by them. But
/// it will record that **you** disagree, which is what this file has always
/// been for, and stop putting the record in front of you.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetAside {
    /// Whose decision it is.
    pub owner: UserRef,
    /// The MusicBrainz release-group identifier, which is the key.
    ///
    /// Globally unique, so no artist is needed to tell two apart, and stable
    /// across a re-fetch and a rescan — where a title is neither.
    pub release_group: String,
    /// The title as it read when it was set aside.
    ///
    /// Kept so a listing can show something a person recognises. Without it the
    /// list is a column of identifiers, and a decision nobody can read is one
    /// nobody can undo.
    pub title: String,
    /// When it was set aside.
    pub created_at: u64,
}

/// Two spellings the owner of the disk says are one musician.
///
/// The second half of artist identity, and the half no authority can settle.
/// `MUSICBRAINZ_ARTISTID` answers for the files that met Picard; for an old
/// rip, a download, a friend's drive, **nobody on earth knows that a particular
/// `O. Osbourne` is Ozzy except the person whose shelf it is**. Comparing the
/// strings cannot stand in for them — a fragment match merges Angus Young with
/// Neil Young — so the program asks instead of guessing, and keeps the answer
/// here, with everything else that was said rather than derived.
///
/// **Both keys use catalogue spelling rules**, because that is how a merge is decided
/// on everywhere else in the program: a statement about `Ozzy  Osbourne` must
/// still be about `ozzy osbourne` on the next scan. They are readable as they
/// stand — unlike a [`SetAside`], whose key is an identifier and which
/// therefore has to carry a title beside it.
///
/// Nothing in an audio file changes, ever. This is a statement about how the
/// shelf is *read*, and `aede merge --forget` takes it back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SameArtist {
    /// Whose statement it is.
    pub owner: UserRef,
    /// The spelling that gives way, folded or literal like the catalogue key.
    pub spelling: String,
    /// The spelling it is filed under, folded or literal like the catalogue key.
    pub filed_as: String,
    /// When it was said.
    pub created_at: u64,
}

/// Everything the user wrote, as it sits on disk.
#[derive(Debug, Clone, Default)]
pub struct UserData {
    /// Physical copies survive rescans independently of their optional digital links.
    pub physical_items: Vec<crate::physical::Record>,
    /// Pending owner-private listening selections and their source-bound coverage.
    pub listen_later: crate::listen_later::Store,
    /// Optional owner-private application preferences; retained across scans and exports.
    pub client_preferences: Vec<ClientPreference>,
    /// One record per owner and target.
    pub annotations: Vec<Annotation>,
    /// Notes and labels attached to graph relationships.
    pub relation_annotations: Vec<RelationAnnotation>,
    /// The most recent plays, oldest first, bounded by [`HISTORY_LIMIT`].
    pub plays: Vec<Play>,
    /// All-time counts, which never forget.
    pub counts: Vec<PlayCount>,
    /// Future native UTC intervals, bounded to 35 days independently of event retention.
    pub native_buckets: Vec<NativeBucket>,
    /// Receipt-time origin of continuous interval collection; unknown after reset/import conflicts.
    pub native_coverage: Vec<NativeCoverage>,
    /// Recent external event identities for bounded idempotent duration updates.
    pub external_listens: Vec<ExternalListen>,
    /// Recent radio visits and their station-declared programme, independent of the retry journal.
    pub radio_history: Vec<ExternalListen>,
    /// Recent podcast visits, including visits awaiting an episode label, independent of the retry journal.
    pub podcast_history: Vec<ExternalListen>,
    /// Recent local video visits, independent of the retry journal.
    pub video_history: Vec<ExternalListen>,
    /// Durable radio/podcast totals; explicit client declarations, not native playback evidence.
    pub external_totals: Vec<ExternalTotal>,
    /// Saved queries, by name.
    pub collections: Vec<Collection>,
    /// Private, ordered static playlists, including repeated/missing tracks.
    pub playlists: Vec<Playlist>,
    /// Client-declared listens with unknown duration/completion, oldest first.
    pub scrobbles: Vec<Scrobble>,
    /// Optional named native-player checkpoints, private to their immutable owner.
    pub playback_states: Vec<PlaybackState>,
    /// One client-declared queue per owner, independent of native resume and listening evidence.
    pub client_queues: Vec<ClientQueue>,
    /// Records taken off the `missing` report — see [`SetAside`].
    pub set_aside: Vec<SetAside>,
    /// Spellings the owner says are one artist — see [`SameArtist`].
    pub same_artist: Vec<SameArtist>,
    /// Names entered for untitled disc tracks, shared by the installation.
    pub disc_names: Vec<crate::disc_names::DiscName>,
    /// Paths of films listed by chapter, shared by the installation.
    pub split_films: Vec<String>,
    /// Last observed evidence for referenced files, used for safe relocation.
    pub track_identities: Vec<TrackIdentity>,
    /// Explicit owner-scoped reattachments, retained for conflict-safe undo.
    pub relinks: Vec<Relink>,
}

impl UserData {
    /// The record for one owner and target, if there is one.
    pub fn find(&self, owner: &str, target: &EntityRef) -> Option<&Annotation> {
        self.annotations
            .iter()
            .find(|a| a.owner == owner && &a.target == target)
    }

    /// Notes by this owner containing the query, with literal matching for symbol-only queries.
    pub fn notes_containing<'a>(
        &'a self,
        owner: &'a str,
        query: &'a str,
    ) -> impl Iterator<Item = (&'a EntityRef, &'a str)> {
        let search = text::SearchText::new(query);
        self.annotations
            .iter()
            .filter(move |annotation| annotation.owner == owner)
            .filter_map(move |annotation| {
                let note = annotation.note.as_deref()?;
                search
                    .as_ref()?
                    .occurs_in(note)
                    .then_some((&annotation.target, note))
            })
    }

    /// The record for one owner and target, opening one if needed.
    ///
    /// `now` stamps a record that did not exist; an existing one keeps its
    /// creation date and has its `updated_at` moved by the caller.
    pub fn entry(&mut self, owner: &str, target: &EntityRef, now: u64) -> &mut Annotation {
        let found = self
            .annotations
            .iter()
            .position(|a| a.owner == owner && &a.target == target);
        let at = match found {
            Some(at) => at,
            None => {
                self.annotations.push(Annotation {
                    owner: owner.to_string(),
                    target: target.clone(),
                    created_at: now,
                    updated_at: now,
                    ..Default::default()
                });
                self.annotations.len() - 1
            }
        };
        &mut self.annotations[at]
    }

    /// Drops the records that no longer say anything.
    ///
    /// Called after every change, so that un-loving the one album somebody ever
    /// loved leaves nothing behind.
    /// Refuses cleanup if deleting the first exact legacy record would expose
    /// another retained annotation. The error leaves both tables untouched.
    pub fn forget_empty(&mut self) -> Result<(), crate::store::StoreError> {
        self.forget_empty_checked(None)
    }

    /// Also refuses cleanup that would expose a retained catalogue alias.
    pub fn forget_empty_for_catalog(
        &mut self,
        catalog: &Catalog,
    ) -> Result<(), crate::store::StoreError> {
        self.forget_empty_checked(Some(catalog))
    }

    fn forget_empty_checked(
        &mut self,
        catalog: Option<&Catalog>,
    ) -> Result<(), crate::store::StoreError> {
        {
            let mut first = BTreeMap::new();
            for annotation in &self.annotations {
                let empty = annotation.is_empty();
                if *first
                    .entry((annotation.owner.as_str(), &annotation.target))
                    .or_insert(empty)
                    && !empty
                {
                    return Err(crate::store::StoreError::Invalid(
                        "clearing annotations would expose retained duplicates",
                    ));
                }
            }
            if let Some(catalog) = catalog {
                let kinds: BTreeSet<_> = first
                    .iter()
                    .filter_map(|((_, target), empty)| {
                        (*empty
                            && matches!(
                                target.kind,
                                EntityKind::Artist | EntityKind::Release | EntityKind::Recording
                            ))
                        .then_some(target.kind)
                    })
                    .collect();
                if !kinds.is_empty() {
                    let index = identity::ReferenceIndex::new(catalog, kinds);
                    for (&(owner, target), &empty) in &first {
                        if !empty
                            && let Some(id) = index.resolve(target)
                            && let Some(canonical) = EntityRef::of(catalog, target.kind, id)
                            && first.get(&(owner, &canonical)) == Some(&true)
                        {
                            return Err(crate::store::StoreError::Invalid(
                                "clearing annotations would expose retained alternate references",
                            ));
                        }
                    }
                }
            }
        }
        self.annotations.retain(|a| !a.is_empty());
        self.relation_annotations.retain(|a| !a.is_empty());
        Ok(())
    }

    /// Personal annotation for one relation, if one exists.
    pub fn find_relation(
        &self,
        owner: &str,
        relation: &crate::graph::RelationRef,
    ) -> Option<&RelationAnnotation> {
        self.relation_annotations
            .iter()
            .find(|annotation| annotation.owner == owner && &annotation.relation == relation)
    }

    /// Finds one owner’s credit context across exact catalog identity aliases.
    ///
    /// An exact reference wins. A unique equivalent credit is usable when the
    /// catalog can resolve both endpoints; ambiguous aliases select nothing.
    /// Other relationship kinds retain exact-reference behavior.
    pub fn find_relation_in(
        &self,
        catalog: &Catalog,
        owner: &str,
        relation: &crate::graph::RelationRef,
    ) -> Option<&RelationAnnotation> {
        match self.relation_annotation_match(catalog, owner, relation) {
            RelationAnnotationMatch::Unique(index) => self.relation_annotations.get(index),
            RelationAnnotationMatch::Absent | RelationAnnotationMatch::Ambiguous => None,
        }
    }

    /// Opens existing credit context without combining historical annotations.
    /// A new credit keeps its known artist MBID when local tags later disappear.
    pub fn relation_entry_in(
        &mut self,
        catalog: &Catalog,
        owner: &str,
        relation: &crate::graph::RelationRef,
        now: u64,
    ) -> Result<&mut RelationAnnotation, String> {
        match self.relation_annotation_match(catalog, owner, relation) {
            RelationAnnotationMatch::Unique(index) => Ok(&mut self.relation_annotations[index]),
            RelationAnnotationMatch::Ambiguous => Err(
                "several saved annotations match this credit; use their exact saved references"
                    .into(),
            ),
            RelationAnnotationMatch::Absent => {
                let reference = if relation.kind.starts_with("credit:") {
                    crate::graph::canonical_credit_relation(catalog, relation.clone())
                } else {
                    relation.clone()
                };
                Ok(self.relation_entry(owner, &reference, now))
            }
        }
    }

    /// Removes one exact or uniquely equivalent owner annotation.
    /// Ambiguous history or an exact duplicate that would become visible
    /// prevents removal.
    pub fn remove_relation_in(
        &mut self,
        catalog: &Catalog,
        owner: &str,
        relation: &crate::graph::RelationRef,
    ) -> Result<bool, String> {
        match self.relation_annotation_match(catalog, owner, relation) {
            RelationAnnotationMatch::Unique(index) => {
                let selected = &self.relation_annotations[index];
                if self.relation_annotations[index + 1..].iter().any(|row| {
                    row.owner == owner && row.relation == selected.relation && !row.is_empty()
                }) {
                    return Err("clearing this annotation would expose a retained duplicate".into());
                }
                self.relation_annotations.remove(index);
                Ok(true)
            }
            RelationAnnotationMatch::Absent => Ok(false),
            RelationAnnotationMatch::Ambiguous => Err(
                "several saved annotations match this credit; use their exact saved references"
                    .into(),
            ),
        }
    }

    fn relation_annotation_match(
        &self,
        catalog: &Catalog,
        owner: &str,
        relation: &crate::graph::RelationRef,
    ) -> RelationAnnotationMatch {
        if let Some(index) = self
            .relation_annotations
            .iter()
            .position(|annotation| annotation.owner == owner && &annotation.relation == relation)
        {
            return RelationAnnotationMatch::Unique(index);
        }
        if !relation.kind.starts_with("credit:") {
            return RelationAnnotationMatch::Absent;
        }
        let mut matching =
            self.relation_annotations
                .iter()
                .enumerate()
                .filter(|(_, annotation)| {
                    annotation.owner == owner
                        && same_annotation_relation(catalog, &annotation.relation, relation)
                });
        match (matching.next(), matching.next()) {
            (None, _) => RelationAnnotationMatch::Absent,
            (Some((index, _)), None) => RelationAnnotationMatch::Unique(index),
            (Some(_), Some(_)) => RelationAnnotationMatch::Ambiguous,
        }
    }

    /// Opens the personal annotation for one relation.
    pub fn relation_entry(
        &mut self,
        owner: &str,
        relation: &crate::graph::RelationRef,
        now: u64,
    ) -> &mut RelationAnnotation {
        let found = self
            .relation_annotations
            .iter()
            .position(|annotation| annotation.owner == owner && &annotation.relation == relation);
        let index = match found {
            Some(index) => index,
            None => {
                self.relation_annotations.push(RelationAnnotation {
                    owner: owner.to_string(),
                    relation: relation.clone(),
                    note: None,
                    tags: BTreeSet::new(),
                    created_at: now,
                    updated_at: now,
                });
                self.relation_annotations.len() - 1
            }
        };
        &mut self.relation_annotations[index]
    }

    /// Copies annotations, transferring playback settings only between targets of the applicable kind.
    ///
    /// Returns `false` when there was nothing to copy — which is worth telling
    /// the user, since a silent success there means they typed the wrong name
    /// and will not find out until they look.
    pub fn copy(&mut self, owner: &str, from: &EntityRef, to: &EntityRef, now: u64) -> bool {
        let Some(source) = self.find(owner, from).cloned() else {
            return false;
        };
        let target = self.entry(owner, to, now);
        target.loved = source.loved;
        match (from.kind, to.kind) {
            (EntityKind::Track, EntityKind::Track) => target.album_hidden = source.album_hidden,
            (EntityKind::Release, EntityKind::Release) => target.album_dsp = source.album_dsp,
            _ => {}
        }
        target.rating = source.rating;
        target.note = source.note.clone();
        target.tags = source.tags;
        target.mark_updated(now);
        true
    }

    /// Takes back the most recent play of a track, log and counter together.
    ///
    /// The counter is not a summary of the log — the log is bounded at
    /// [`HISTORY_LIMIT`] and the counter is not — so a removal that touched one
    /// and not the other would leave a track played "three times" with two
    /// plays behind it, and nothing on screen to say which was right. They are
    /// written together by [`UserData::record_play`] and they are taken back
    /// together here.
    ///
    /// Returns `false` when there was nothing to take back, which the caller
    /// says rather than reporting a removal that did not happen.
    pub fn forget_last_play(&mut self, owner: &str, track: &EntityRef) -> bool {
        let Some(index) = self
            .plays
            .iter()
            .rposition(|p| p.owner == owner && &p.track == track)
        else {
            // The log may have rolled the play off its front while the counter
            // still holds it. Decrementing on a play nobody can point at would
            // be guessing, so it is refused.
            return false;
        };
        let removed = self.plays.remove(index);
        self.listen_later
            .completed
            .retain(|proof| proof.owner != owner || proof.reference != track.to_token());
        for entry in self
            .listen_later
            .iter_mut()
            .filter(|entry| entry.owner == owner)
        {
            for coverage in entry
                .tracks
                .iter_mut()
                .filter(|coverage| coverage.reference == track.to_token())
            {
                coverage.spans.clear();
                coverage.end_us = None;
                coverage.limited = false;
            }
        }

        listening_buckets::undo(self, &removed, crate::clock::now_seconds());
        if let Some(counter) = self
            .counts
            .iter_mut()
            .find(|c| c.owner == owner && &c.track == track)
        {
            listening_totals::undo(counter, &removed, &self.plays, &self.scrobbles);
        }
        self.counts
            .retain(|c| c.count > 0 || c.owner != owner || &c.track != track);
        true
    }

    /// Counts an owner's retained listens and per-track counters without changing them.
    ///
    /// Includes native plays, external history and client scrobbles, matching
    /// [`Self::forget_history`]. External duration totals and retry records are separate.
    pub fn history_counts(&self, owner: &str) -> (usize, usize) {
        let external = [
            &self.radio_history,
            &self.podcast_history,
            &self.video_history,
        ]
        .into_iter()
        .map(|visits| visits.iter().filter(|row| row.owner == owner).count())
        .sum::<usize>();
        let plays = external
            + self.plays.iter().filter(|p| p.owner == owner).count()
            + self.scrobbles.iter().filter(|p| p.owner == owner).count();
        let counts = self.counts.iter().filter(|c| c.owner == owner).count();
        (plays, counts)
    }

    /// Forgets an owner's native plays, external history and client scrobbles.
    ///
    /// Native events, declared scrobbles and counters are cleared together;
    /// external duration totals and retry protection have their own separate lifetime.
    /// Returns how many events/declarations and how many counters went,
    /// because "your history is cleared" is a claim nobody
    /// can check and a number is.
    pub fn forget_history(&mut self, owner: &str) -> (usize, usize) {
        let result = self.history_counts(owner);
        self.listen_later
            .completed
            .retain(|proof| proof.owner != owner);
        for entry in self
            .listen_later
            .iter_mut()
            .filter(|entry| entry.owner == owner)
        {
            for coverage in &mut entry.tracks {
                coverage.spans.clear();
                coverage.end_us = None;
                coverage.limited = false;
            }
        }

        for visits in [
            &mut self.radio_history,
            &mut self.podcast_history,
            &mut self.video_history,
        ] {
            visits.retain(|row| row.owner != owner);
        }
        self.plays.retain(|p| p.owner != owner);
        self.scrobbles.retain(|p| p.owner != owner);
        self.counts.retain(|c| c.owner != owner);
        identity::prune_track_identities(self);
        listening_buckets::reset(self, owner, crate::clock::now_seconds());
        result
    }

    /// Records one listen: the bounded log and the all-time counter together.
    ///
    /// Both, always — see [`UserData::forget_last_play`] for why the two must
    /// never be written apart.
    pub fn record_play(&mut self, play: Play) {
        listening_buckets::record(self, &play, crate::clock::now_seconds());
        match self
            .counts
            .iter_mut()
            .find(|c| c.owner == play.owner && c.track == play.track)
        {
            Some(counter) => {
                listening_totals::record(counter, &play);
                aede_history::Counts {
                    visits: &mut counter.count,
                    completions: &mut counter.completed_count,
                }
                .record(play.completed);
                counter.last_played = counter.last_played.max(play.at);
            }
            None => self.counts.push(PlayCount {
                owner: play.owner.clone(),
                track: play.track.clone(),
                count: 1,
                completed_count: u32::from(play.completed),
                native_ms: Some(play.ms_played),
                native_count: Some(1),
                last_played: play.at,
            }),
        }
        self.plays.push(play);
        // Offline clients can submit older listens after newer ones. Stable
        // ordering keeps equal-time events in arrival order without deduping.
        self.plays.sort_by_key(|play| play.at);
        // Oldest first, so the excess falls off the front.
        history::retain(&mut self.plays, |play| &play.owner);
    }

    /// A saved query by name, compared without regard to case or accents:
    /// somebody typing `aede collection Metal` means the one they saved as
    /// "metal".
    pub fn collection(&self, owner: &str, name: &str) -> Option<&Collection> {
        let wanted = collections::name_key(name);
        self.collections
            .iter()
            .find(|c| c.owner == owner && collections::name_key(&c.name) == wanted)
    }

    /// Saves a query under a name, replacing one of the same name.
    ///
    /// Returns `true` when a collection was replaced, which the caller says out
    /// loud: overwriting somebody's saved query in silence is how they find out
    /// a week later.
    pub fn save_collection(
        &mut self,
        owner: &str,
        name: &str,
        expression: &str,
        now: u64,
    ) -> Result<bool, String> {
        let wanted = collections::name_key(name);
        if let Some(existing) = self
            .collections
            .iter_mut()
            .find(|c| c.owner == owner && collections::name_key(&c.name) == wanted)
        {
            existing.expression = expression.to_string();
            existing.mark_updated(now);
            return Ok(true);
        }
        let id = format!("collection-{}", crate::accounts::random_token()?);
        if self.collections.iter().any(|row| row.id == id) {
            return Err("collection identifier collision".into());
        }
        self.collections.push(Collection {
            id,
            owner: owner.to_string(),
            name: name.to_string(),
            expression: expression.to_string(),
            favourite: false,
            created_at: now,
            updated_at: now,
        });
        Ok(false)
    }

    /// Drops a saved query; `false` when there was none by that name.
    pub fn forget_collection(&mut self, owner: &str, name: &str) -> bool {
        let wanted = collections::name_key(name);
        let before = self.collections.len();
        self.collections
            .retain(|c| !(c.owner == owner && collections::name_key(&c.name) == wanted));
        self.collections.len() != before
    }

    /// How many times one person played a track, all-time.
    pub fn play_count(&self, owner: &str, track: &EntityRef) -> u32 {
        self.counts
            .iter()
            .find(|c| c.owner == owner && &c.track == track)
            .map(|c| c.count)
            .unwrap_or(0)
    }
}

// --------------------------------------------------------------------------
// On disk
// --------------------------------------------------------------------------

/// Where the user file sits inside a data folder.
pub fn user_path(data_dir: &std::path::Path) -> std::path::PathBuf {
    data_dir.join(USER_FILE)
}

/// Save through the selected backend under the data-directory writer lock.
pub fn save(data: &UserData, path: &std::path::Path) -> Result<(), crate::store::StoreError> {
    let document = validated_document(data)?;
    if let Some(db) = sqlite::selected(path)? {
        return sqlite::save(&db, document);
    }
    stage_json(document, path)?
        .publish()
        .map_err(std::io::Error::other)?;
    Ok(())
}

pub(crate) fn stage(
    data: &UserData,
    path: &std::path::Path,
) -> Result<crate::copy::TemporaryOutput, crate::store::StoreError> {
    let document = validated_document(data)?;
    if let Some(db) = sqlite::selected(path)? {
        return sqlite::stage(&db, document);
    }
    stage_json(document, path)
}

fn stage_json(
    document: crate::json::Json,
    path: &std::path::Path,
) -> Result<crate::copy::TemporaryOutput, crate::store::StoreError> {
    let text = document
        .to_string_pretty_bounded(USER_MAX_BYTES)
        .map_err(|_| crate::store::StoreError::Invalid("personal store byte limit exceeded"))?;
    Ok(crate::atomic_file::stage(path, text.as_bytes())?)
}

fn validated_document(data: &UserData) -> Result<crate::json::Json, crate::store::StoreError> {
    if data
        .annotations
        .iter()
        .any(|a| a.preferred_edition && a.target.kind != EntityKind::Release)
    {
        return Err(crate::store::StoreError::Invalid(
            "preferred edition requires a release",
        ));
    }
    if data.annotations.iter().any(|a| {
        !a.excluded_videos.is_empty()
            && (a.target.kind != EntityKind::Release
                || a.excluded_videos.len() > 256
                || !a.excluded_videos.iter().all(|id| valid_video_id(id)))
    }) {
        return Err(crate::store::StoreError::Invalid("invalid excluded videos"));
    }
    crate::physical::validate(&data.physical_items)?;
    collections::validate(data)?;
    relink::validate_ids(&data.relinks)?;
    preferences::validate(&data.client_preferences)?;
    history::validate(data)?;
    playlists::validate(data)?;
    playback::validate(data)?;
    queue::validate(&data.client_queues)?;
    external::validate(data)?;
    crate::listen_later::codec::validate(&data.listen_later)?;
    listening_buckets::validate(data)?;
    let document = to_json(data);
    document
        .check_pretty_size(USER_MAX_BYTES)
        .map_err(|_| crate::store::StoreError::Invalid("personal store byte limit exceeded"))?;
    Ok(document)
}

/// Loads what the user wrote; `Ok(None)` when nothing has been written yet.
pub fn load(path: &std::path::Path) -> Result<Option<UserData>, crate::store::StoreError> {
    if let Some(db) = sqlite::selected(path)? {
        return sqlite::load(&db).map(Some);
    }
    load_json(path)
}

/// Read the named portable personal document without selecting a sibling database.
pub fn load_json(path: &std::path::Path) -> Result<Option<UserData>, crate::store::StoreError> {
    let text = match crate::store::read_text_bounded(path, USER_MAX_BYTES as u64) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) if error.kind() == std::io::ErrorKind::FileTooLarge => {
            return Err(crate::store::StoreError::Invalid(
                "personal store byte limit exceeded",
            ));
        }
        Err(error) => return Err(error.into()),
    };
    parse_document(&text).map(Some)
}

fn parse_document(text: &str) -> Result<UserData, crate::store::StoreError> {
    let value = crate::json::parse_unique_keys(text).map_err(crate::store::StoreError::Parse)?;
    from_json(&value)
}

/// The document, one array per table.
pub fn to_json(data: &UserData) -> crate::json::Json {
    use crate::json::Json;
    let mut root = Json::obj();
    root.set("format_version", USER_FORMAT_VERSION.into());

    let annotations: Vec<Json> = data
        .annotations
        .iter()
        .map(|a| {
            let mut o = Json::obj();
            o.set("owner", a.owner.as_str().into());
            o.set("target", a.target.to_token().into());
            if a.loved {
                o.set("loved", Json::Bool(true));
            }
            if a.album_hidden {
                o.set("album_hidden", Json::Bool(true));
            }
            if !a.excluded_videos.is_empty() {
                o.set(
                    "excluded_videos",
                    Json::Arr(a.excluded_videos.iter().cloned().map(Json::from).collect()),
                );
            }
            if a.preferred_edition {
                o.set("preferred_edition", Json::Bool(true));
            }
            if let Some(profile) = &a.album_dsp {
                o.set("album_dsp", profile.document().into());
            }
            if let Some(rating) = a.rating {
                o.set("rating", u32::from(rating).into());
            }
            // A blank note — `Some("")`, or whitespace only — says nothing
            // `None` did not already say, and writing the key anyway would
            // hand a reader of this file (or the next `--import` of it) the
            // exact record `forget_empty` exists to drop on the way in.
            if let Some(note) = a.note.as_deref().filter(|n| !n.trim().is_empty()) {
                o.set("note", note.into());
            }
            if !a.tags.is_empty() {
                o.set(
                    "tags",
                    Json::Arr(a.tags.iter().map(|t| t.as_str().into()).collect()),
                );
            }
            o.set("created_at", a.created_at.into());
            o.set("updated_at", a.updated_at.into());
            o
        })
        .collect();
    root.set("annotations", Json::Arr(annotations));

    let relation_annotations: Vec<Json> = data
        .relation_annotations
        .iter()
        .map(|annotation| {
            let mut row = Json::obj();
            row.set("owner", annotation.owner.as_str().into());
            row.set("source", annotation.relation.source.to_token().into());
            row.set("relation", annotation.relation.kind.as_str().into());
            row.set("target", annotation.relation.target.to_token().into());
            row.set("provenance", annotation.relation.provenance.as_str().into());
            if let Some(source_id) = &annotation.relation.source_id {
                row.set("source_id", source_id.as_str().into());
            }
            if let Some(note) = annotation
                .note
                .as_deref()
                .filter(|note| !note.trim().is_empty())
            {
                row.set("note", note.into());
            }
            if !annotation.tags.is_empty() {
                row.set(
                    "tags",
                    Json::Arr(
                        annotation
                            .tags
                            .iter()
                            .map(|tag| tag.as_str().into())
                            .collect(),
                    ),
                );
            }
            row.set("created_at", annotation.created_at.into());
            row.set("updated_at", annotation.updated_at.into());
            row
        })
        .collect();
    root.set("relation_annotations", Json::Arr(relation_annotations));

    let plays: Vec<Json> = data
        .plays
        .iter()
        .map(|p| {
            let mut o = Json::obj();
            o.set("owner", p.owner.as_str().into());
            o.set("track", p.track.to_token().into());
            o.set("at", p.at.into());
            o.set("ms_played", p.ms_played.into());
            if let Some(position) = p.position_ms {
                o.set("position_ms", position.into());
            }
            o.set("completed", Json::Bool(p.completed));
            o
        })
        .collect();
    root.set("plays", Json::Arr(plays));

    let counts: Vec<Json> = data
        .counts
        .iter()
        .map(|c| {
            let mut o = Json::obj();
            o.set("owner", c.owner.as_str().into());
            o.set("track", c.track.to_token().into());
            o.set("count", c.count.into());
            o.set("completed_count", c.completed_count.into());
            listening_totals::write(c, &mut o);
            o.set("last_played", c.last_played.into());
            o
        })
        .collect();
    root.set("counts", Json::Arr(counts));

    let collections: Vec<Json> = data
        .collections
        .iter()
        .map(|c| {
            let mut o = Json::obj();
            o.set("id", c.id.as_str().into());
            o.set("owner", c.owner.as_str().into());
            o.set("name", c.name.as_str().into());
            o.set("query", c.expression.as_str().into());
            if c.favourite {
                o.set("favourite", true.into());
            }
            o.set("created_at", c.created_at.into());
            o.set("updated_at", c.updated_at.into());
            o
        })
        .collect();
    root.set("collections", Json::Arr(collections));
    playlists::write_tables(data, &mut root);
    playback::write_table(data, &mut root);
    queue::write(&data.client_queues, &mut root);
    preferences::write(data, &mut root);
    crate::physical::write(&data.physical_items, &mut root);
    external::write(data, &mut root);
    crate::listen_later::codec::write(data, &mut root);
    listening_buckets::write(data, &mut root);

    let set_aside: Vec<Json> = data
        .set_aside
        .iter()
        .map(|a| {
            let mut o = Json::obj();
            o.set("owner", a.owner.as_str().into());
            o.set("release_group", a.release_group.as_str().into());
            o.set("title", a.title.as_str().into());
            o.set("created_at", a.created_at.into());
            o
        })
        .collect();
    root.set("set_aside", Json::Arr(set_aside));

    let same_artist: Vec<Json> = data
        .same_artist
        .iter()
        .map(|m| {
            let mut o = Json::obj();
            o.set("owner", m.owner.as_str().into());
            o.set("spelling", m.spelling.as_str().into());
            o.set("filed_as", m.filed_as.as_str().into());
            o.set("created_at", m.created_at.into());
            o
        })
        .collect();
    root.set("same_artist", Json::Arr(same_artist));
    if !data.disc_names.is_empty() {
        root.set(
            "disc_names",
            Json::Arr(data.disc_names.iter().map(|row| row.to_json()).collect()),
        );
    }
    if !data.split_films.is_empty() {
        let films = data.split_films.iter().map(|path| path.as_str().into());
        root.set("split_films", Json::Arr(films.collect()));
    }
    root.set(
        "track_identities",
        Json::Arr(
            data.track_identities
                .iter()
                .map(TrackIdentity::to_json)
                .collect(),
        ),
    );
    root.set(
        "relinks",
        Json::Arr(data.relinks.iter().map(Relink::to_json).collect()),
    );
    root
}

fn read_owner(row: &crate::json::Json) -> Result<UserRef, crate::store::StoreError> {
    match row.get("owner") {
        // Older documents can omit ownership; a present unreadable owner
        // must never transfer a personal statement to the local account.
        None => Ok(LOCAL_USER.into()),
        Some(crate::json::Json::Str(owner)) => Ok(owner.clone()),
        Some(_) => Err(crate::store::StoreError::Invalid(
            "personal owner must be a string",
        )),
    }
}

fn read_filing_date(row: &crate::json::Json) -> Result<u64, crate::store::StoreError> {
    match row.get("created_at") {
        None | Some(crate::json::Json::Null) => Ok(0),
        Some(value) => value.as_u64().ok_or(crate::store::StoreError::Invalid(
            "invalid personal filing date",
        )),
    }
}

/// Reads the document back.
///
/// Invalid annotation or listening targets and damaged track relocation
/// evidence fail admission to preserve the original document.
/// Missing optional tables remain compatible with old stores. A present table
/// of the wrong JSON type is refused before a later write can empty it.
/// New static-playlist and scrobble rows are strictly validated: malformed or
/// oversized rows fail the load, preserving the original file for recovery.
pub fn from_json(value: &crate::json::Json) -> Result<UserData, crate::store::StoreError> {
    let data = read_document(value)?;
    // Include legacy defaults and undo snapshots in the complete budget;
    // a snapshot refusal must not silently erase its enclosing audit event.
    to_json(&data)
        .check_pretty_size(USER_MAX_BYTES)
        .map_err(|_| crate::store::StoreError::Invalid("personal store byte limit exceeded"))?;
    Ok(data)
}

// Legacy absent/null defaults remain readable, but a supplied annotation
// value must never disappear when a protected read/modify/save publishes it.
fn validate_annotation_fields(row: &crate::json::Json) -> Result<(), crate::store::StoreError> {
    use crate::store::stored_fields;
    stored_fields(
        row,
        &["note"],
        |value| value.as_str().is_some(),
        "invalid personal annotation text",
    )?;
    stored_fields(
        row,
        &["created_at", "updated_at"],
        |value| value.as_u64().is_some(),
        "invalid personal annotation date",
    )?;
    stored_fields(
        row,
        &["tags"],
        |value| {
            value
                .as_arr()
                .is_some_and(|tags| tags.iter().all(|tag| tag.as_str().is_some()))
        },
        "invalid personal annotation tags",
    )
}

fn read_document(value: &crate::json::Json) -> Result<UserData, crate::store::StoreError> {
    value
        .check_pretty_size(USER_MAX_BYTES)
        .map_err(|_| crate::store::StoreError::Invalid("personal store byte limit exceeded"))?;
    use crate::store::StoreError;
    let found = value.field_u32("format_version").unwrap_or(0);
    if !matches!(found, 1..=USER_FORMAT_VERSION) {
        return Err(StoreError::Version {
            found,
            expected: USER_FORMAT_VERSION,
        });
    }
    for (table, message) in [
        ("annotations", "user annotations must be an array"),
        (
            "relation_annotations",
            "user relation annotations must be an array",
        ),
        ("plays", "user plays must be an array"),
        ("counts", "user counts must be an array"),
        ("collections", "user collections must be an array"),
        ("playlists", "user playlists must be an array"),
        ("scrobbles", "user scrobbles must be an array"),
        ("playback_states", "user playback states must be an array"),
        ("client_queues", "user client queues must be an array"),
        ("set_aside", "user set-aside decisions must be an array"),
        ("same_artist", "user artist decisions must be an array"),
        ("track_identities", "user track identities must be an array"),
        ("relinks", "user relink history must be an array"),
    ] {
        if value
            .get(table)
            .is_some_and(|value| value.as_arr().is_none())
        {
            return Err(StoreError::Invalid(message));
        }
    }
    let mut data = UserData {
        physical_items: crate::physical::read(value)?,
        disc_names: crate::disc_names::read(value)?,
        split_films: crate::film_chapters::read(value)?,
        client_preferences: preferences::read(value)?,
        playlists: playlists::read_playlists(value)?,
        scrobbles: playlists::read_scrobbles(value)?,
        playback_states: playback::read_states(value)?,
        client_queues: queue::read(value)?,
        track_identities: identity::read(value)?,
        relinks: value
            .get("relinks")
            .and_then(crate::json::Json::as_arr)
            .unwrap_or(&[])
            .iter()
            .map(|row| {
                crate::store::stored_fields(
                    row,
                    &["origin_id", "undone_at"],
                    |value| value.as_u64().is_some(),
                    "invalid personal relink identity or date",
                )?;
                Relink::from_json(row).ok_or(StoreError::Invalid("invalid personal relink history"))
            })
            .collect::<Result<_, _>>()?,
        ..Default::default()
    };
    relink::validate_ids(&data.relinks)?;
    (data.external_listens, data.external_totals) = external::read(value)?;
    data.radio_history = external::read_history(value, "radio_history")?;
    data.podcast_history = external::read_history(value, "podcast_history")?;
    data.video_history = external::read_history(value, "video_history")?;
    data.listen_later = crate::listen_later::codec::read(value)?;
    (data.native_buckets, data.native_coverage) = listening_buckets::read(value)?;

    for row in value
        .get("annotations")
        .and_then(|v| v.as_arr())
        .unwrap_or(&[])
    {
        validate_annotation_fields(row)?;
        crate::store::stored_fields(
            row,
            &["loved"],
            |value| value.as_bool().is_some(),
            "invalid personal favourite",
        )?;
        crate::store::stored_fields(
            row,
            &["rating"],
            |value| value.as_u32().is_some(),
            "invalid personal rating",
        )?;
        let target = row
            .field_str("target")
            .and_then(|t| EntityRef::parse_token(&t))
            .ok_or(StoreError::Invalid("invalid personal annotation target"))?;
        data.annotations.push(Annotation {
            owner: read_owner(row)?,
            target: target.clone(),
            loved: row.field_bool("loved"),
            album_hidden: match row.get("album_hidden") {
                None | Some(crate::json::Json::Bool(false)) => false,
                Some(crate::json::Json::Bool(true)) if target.kind == EntityKind::Track => true,
                Some(_) => {
                    return Err(crate::store::StoreError::Invalid(
                        "album_hidden must be a track-only boolean",
                    ));
                }
            },
            excluded_videos: match row.get("excluded_videos") {
                None => BTreeSet::new(),
                Some(crate::json::Json::Arr(ids))
                    if target.kind == EntityKind::Release && ids.len() <= 256 =>
                {
                    ids.iter()
                        .map(|id| {
                            id.as_string().filter(|id| valid_video_id(id)).ok_or(
                                crate::store::StoreError::Invalid("invalid excluded video ID"),
                            )
                        })
                        .collect::<Result<_, _>>()?
                }
                _ => return Err(crate::store::StoreError::Invalid("invalid excluded videos")),
            },
            preferred_edition: match row.get("preferred_edition") {
                None | Some(crate::json::Json::Bool(false)) => false,
                Some(crate::json::Json::Bool(true)) if target.kind == EntityKind::Release => true,
                Some(_) => {
                    return Err(crate::store::StoreError::Invalid(
                        "preferred_edition must be a release-only boolean",
                    ));
                }
            },
            album_dsp: match row.get("album_dsp") {
                None => None,
                Some(crate::json::Json::Str(text)) if target.kind == EntityKind::Release => {
                    Some(std::sync::Arc::new(AlbumProfile::parse(text).map_err(
                        |_| crate::store::StoreError::Invalid("invalid album DSP profile"),
                    )?))
                }
                Some(_) => {
                    return Err(crate::store::StoreError::Invalid(
                        "album DSP profile requires a release and a document string",
                    ));
                }
            },
            rating: row.field_u32("rating").map(|r| r.clamp(1, 5) as u8),
            note: row.field_str("note"),
            tags: row
                .get("tags")
                .and_then(|v| v.as_arr())
                .map(|list| list.iter().filter_map(|t| t.as_string()).collect())
                .unwrap_or_default(),
            created_at: row.field_u64("created_at").unwrap_or(0),
            updated_at: row.field_u64("updated_at").unwrap_or(0),
        });
    }

    for row in value
        .get("relation_annotations")
        .and_then(|value| value.as_arr())
        .unwrap_or(&[])
    {
        validate_annotation_fields(row)?;
        crate::store::stored_fields(
            row,
            &["source_id"],
            |value| value.as_str().is_some(),
            "invalid personal relation source identity",
        )?;
        let (Some(source), Some(kind), Some(target), Some(provenance)) = (
            row.field_str("source")
                .and_then(|value| EntityRef::parse_token(&value)),
            row.field_str("relation"),
            row.field_str("target")
                .and_then(|value| EntityRef::parse_token(&value)),
            row.field_str("provenance"),
        ) else {
            return Err(StoreError::Invalid("invalid personal relation reference"));
        };
        let annotation = RelationAnnotation {
            owner: read_owner(row)?,
            relation: crate::graph::RelationRef {
                source,
                kind,
                target,
                provenance,
                source_id: row.field_str("source_id"),
            },
            note: row.field_str("note"),
            tags: row
                .get("tags")
                .and_then(|value| value.as_arr())
                .map(|values| {
                    values
                        .iter()
                        .filter_map(|value| value.as_string())
                        .collect()
                })
                .unwrap_or_default(),
            created_at: row.field_u64("created_at").unwrap_or(0),
            updated_at: row.field_u64("updated_at").unwrap_or(0),
        };
        if !annotation.is_empty() {
            data.relation_annotations.push(annotation);
        }
    }

    for row in value.get("plays").and_then(|v| v.as_arr()).unwrap_or(&[]) {
        crate::store::stored_fields(
            row,
            &["at", "ms_played"],
            |value| value.as_u64().is_some(),
            "invalid personal listening date or duration",
        )?;
        crate::store::stored_fields(
            row,
            &["completed"],
            |value| value.as_bool().is_some(),
            "invalid personal listening completion",
        )?;
        let track = history::read_track(row)?;
        data.plays.push(Play {
            position_ms: match row.get("position_ms") {
                None | Some(crate::json::Json::Null) => None,
                Some(value) => Some(
                    value
                        .as_u64()
                        .filter(|value| *value <= 31_536_000_000)
                        .ok_or(StoreError::Invalid("invalid play position"))?,
                ),
            },
            owner: read_owner(row)?,
            track,
            at: row.field_u64("at").unwrap_or(0),
            ms_played: row.field_u64("ms_played").unwrap_or(0),
            completed: row.field_bool("completed"),
        });
    }

    // Legacy recent evidence can be recovered, but an evicted unknown visit cannot be guessed.
    let mut legacy_completed = BTreeMap::<(&str, &EntityRef), u32>::new();
    for play in data.plays.iter().filter(|play| play.completed) {
        let count = legacy_completed
            .entry((&play.owner, &play.track))
            .or_default();
        *count = count.saturating_add(1);
    }
    for row in value.get("counts").and_then(|v| v.as_arr()).unwrap_or(&[]) {
        crate::store::stored_fields(
            row,
            &["count"],
            |value| value.as_u32().is_some(),
            "invalid personal listening count",
        )?;
        crate::store::stored_fields(
            row,
            &["last_played"],
            |value| value.as_u64().is_some(),
            "invalid personal last-listened date",
        )?;
        let track = history::read_track(row)?;
        let owner = read_owner(row)?;
        let completed_count = match row.get("completed_count") {
            Some(value) => value.as_u32().ok_or(crate::store::StoreError::Invalid(
                "invalid completed listening count",
            ))?,
            None => legacy_completed
                .get(&(owner.as_str(), &track))
                .copied()
                .unwrap_or(0)
                .min(row.field_u32("count").unwrap_or(0)),
        };
        let (native_ms, native_count) = listening_totals::read(row)?;
        data.counts.push(PlayCount {
            owner,
            track,
            count: row.field_u32("count").unwrap_or(0),
            completed_count,
            native_ms,
            native_count,
            last_played: row.field_u64("last_played").unwrap_or(0),
        });
    }
    data.collections = collections::read(value)?;
    for row in value
        .get("set_aside")
        .and_then(crate::json::Json::as_arr)
        .unwrap_or(&[])
    {
        crate::store::stored_fields(
            row,
            &["release_group"],
            |value| value.as_str().is_some(),
            "invalid set-aside release identity",
        )?;
        // No identifier, no decision: the title alone cannot say which record
        // was meant, and a wish list quietly shortened by one is worse than
        // one item too long.
        let Some(release_group) = row.field_str("release_group") else {
            continue;
        };
        crate::store::stored_fields(
            row,
            &["title"],
            |value| value.as_str().is_some(),
            "invalid set-aside release title",
        )?;
        data.set_aside.push(SetAside {
            owner: read_owner(row)?,
            release_group,
            title: row.field_str("title").unwrap_or_default(),
            created_at: read_filing_date(row)?,
        });
    }
    let mut filing_keys = BTreeSet::new();
    for row in value
        .get("same_artist")
        .and_then(crate::json::Json::as_arr)
        .unwrap_or(&[])
    {
        crate::store::stored_fields(
            row,
            &["spelling", "filed_as"],
            |value| value.as_str().is_some(),
            "invalid artist filing spelling",
        )?;
        // Half a statement is not a statement: a row naming one spelling says
        // nothing about which artist it gives way to, and filing it under the
        // empty key would collect every broken row in the file under one
        // artist nobody named.
        let (Some(spelling), Some(filed_as)) =
            (row.field_str("spelling"), row.field_str("filed_as"))
        else {
            continue;
        };
        // Normalised on the way in as well as on the way out. A file edited by
        // hand — which is a thing this format invites, being readable — must
        // not be able to state a merge the program can never match.
        let (Some(spelling), Some(filed_as)) = (
            crate::artist_merge::filing_key(&spelling),
            crate::artist_merge::filing_key(&filed_as),
        ) else {
            continue;
        };
        if spelling == filed_as {
            continue;
        }
        let owner = read_owner(row)?;
        let created_at = read_filing_date(row)?;
        // The first valid decision wins, as when merging imported rules into
        // existing data. A second destination must not join both artists.
        if !filing_keys.insert((owner.clone(), spelling.clone())) {
            continue;
        }
        data.same_artist.push(SameArtist {
            owner,
            spelling,
            filed_as,
            created_at,
        });
    }
    // Older writers stored arrival order. Normalize in memory so readers and
    // undo operations use event time without changing counts or losing events.
    data.plays.sort_by_key(|play| play.at);
    history::validate(&data)?;
    external::validate(&data)?;
    crate::listen_later::codec::validate(&data.listen_later)?;
    listening_buckets::validate(&data)?;
    Ok(data)
}

/// What a merge did, so that an import can say it rather than be trusted.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Merge {
    /// Records that did not exist here.
    pub added: usize,
    /// Records replaced because the incoming one was written later.
    pub updated: usize,
    /// Records left alone because what is here is newer.
    pub kept: usize,
    /// Native listening events or client declarations newly added to their logs.
    pub plays: usize,
    /// Saved queries taken in.
    pub collections: usize,
}

/// Folds one set of user data into another.
///
/// **Merging, never replacing.** Someone restoring half a backup wants their
/// two halves, not the older one; and an import that emptied what was already
/// there would be the one operation in this program capable of losing
/// everything at once.
///
/// The rule is the same everywhere: the record written **last** wins, and the
/// one that lost is reported rather than dropped in silence. Play counters take
/// the larger of the two, since a count is a total and neither side ever
/// counted the other's listens.
/// Recent listening events reserve exact matches before pairing compatible
/// occurrences, retaining their multiplicity and making reimports idempotent.
/// Importing relink history preserves the audit trail without replaying commands.
/// Native-player profiles are imported only when absent locally: an import
/// never rewinds an existing device checkpoint, even if its timestamp is older.
pub fn merge(into: &mut UserData, incoming: UserData) -> Merge {
    let mut report = Merge::default();
    let previous_native_owners: BTreeSet<_> = into
        .counts
        .iter()
        .map(|row| row.owner.clone())
        .chain(into.native_coverage.iter().map(|row| row.owner.clone()))
        .collect();
    let mut changed_native_owners = BTreeSet::new();
    let previous_native_tracks: BTreeSet<_> = into
        .counts
        .iter()
        .map(|row| (row.owner.clone(), row.track.clone()))
        .collect();
    let mut changed_native_tracks = BTreeSet::new();
    for proof in incoming.listen_later.completed {
        if !into
            .listen_later
            .completed
            .iter()
            .any(|known| known.owner == proof.owner && known.reference == proof.reference)
        {
            into.listen_later.completed.push(proof);
        }
    }
    for entry in incoming.listen_later.entries {
        if !into
            .listen_later
            .iter()
            .any(|known| known.owner == entry.owner && known.reference == entry.reference)
        {
            into.listen_later.push(entry);
        }
    }
    crate::physical::merge(&mut into.physical_items, incoming.physical_items);
    for entry in incoming.client_preferences {
        if !into
            .client_preferences
            .iter()
            .any(|known| known.owner == entry.owner && known.key == entry.key)
        {
            into.client_preferences.push(entry);
        }
    }
    playlists::merge(into, incoming.playlists, incoming.scrobbles, &mut report);
    playback::merge(into, incoming.playback_states, &mut report);
    queue::merge(into, incoming.client_queues, &mut report);
    external::merge_history(&mut into.radio_history, incoming.radio_history);
    external::merge_history(&mut into.podcast_history, incoming.podcast_history);
    external::merge_history(&mut into.video_history, incoming.video_history);
    external::merge(
        into,
        incoming.external_listens,
        incoming.external_totals,
        &mut report,
    );

    // These are evidence and an audit trail, not commands to replay. Preserve
    // local evidence on conflict; imported history never moves current data.
    for identity in incoming.track_identities {
        if !into
            .track_identities
            .iter()
            .any(|known| known.path == identity.path)
        {
            into.track_identities.push(identity);
        }
    }
    for mut event in incoming.relinks {
        let known = into.relinks.iter_mut().find(|known| {
            known.origin_id == event.origin_id
                && known.owner == event.owner
                && known.from == event.from
                && known.to == event.to
                && known.at == event.at
                && known.before.annotations == event.before.annotations
                && known.before.plays == event.before.plays
                && known.before.counts == event.before.counts
                && known.before.relation_annotations == event.before.relation_annotations
                && known.before.playlists == event.before.playlists
                && known.before.scrobbles == event.before.scrobbles
                && known.before.client_queues == event.before.client_queues
        });
        if let Some(known) = known {
            // An older copy of the audit record cannot erase an observed undo.
            known.undone_at = known.undone_at.or(event.undone_at);
            continue;
        }
        if into.relinks.iter().any(|known| known.id == event.id) {
            let Some(next) = into
                .relinks
                .iter()
                .map(|known| known.id)
                .max()
                .unwrap_or(0)
                .checked_add(1)
            else {
                continue;
            };
            event.id = next;
        }
        into.relinks.push(event);
    }

    for annotation in incoming.annotations {
        match into
            .annotations
            .iter_mut()
            .find(|a| a.owner == annotation.owner && a.target == annotation.target)
        {
            Some(existing)
                if aede_reconciliation::decide(
                    Some(existing.updated_at),
                    annotation.updated_at,
                ) == aede_reconciliation::Decision::Keep =>
            {
                report.kept += 1
            }
            Some(existing) => {
                *existing = annotation;
                report.updated += 1;
            }
            None => {
                into.annotations.push(annotation);
                report.added += 1;
            }
        }
    }

    for annotation in incoming.relation_annotations {
        match into.relation_annotations.iter_mut().find(|existing| {
            existing.owner == annotation.owner && existing.relation == annotation.relation
        }) {
            Some(existing)
                if aede_reconciliation::decide(
                    Some(existing.updated_at),
                    annotation.updated_at,
                ) == aede_reconciliation::Decision::Keep =>
            {
                report.kept += 1
            }
            Some(existing) => {
                *existing = annotation;
                report.updated += 1;
            }
            None => {
                into.relation_annotations.push(annotation);
                report.added += 1;
            }
        }
    }

    let matched = history::match_plays(&into.plays, &incoming.plays);
    for (play, held) in incoming.plays.into_iter().zip(matched) {
        if let Some(index) = held {
            let existing = &mut into.plays[index];
            existing.position_ms = existing.position_ms.or(play.position_ms);
        } else {
            if previous_native_owners.contains(&play.owner) {
                changed_native_owners.insert(play.owner.clone());
            }
            let key = (play.owner.clone(), play.track.clone());
            if previous_native_tracks.contains(&key) {
                changed_native_tracks.insert(key);
            }
            into.plays.push(play);
            report.plays += 1;
        }
    }
    into.plays.sort_by_key(|p| p.at);
    history::retain(&mut into.plays, |play| &play.owner);

    for count in incoming.counts {
        match into
            .counts
            .iter_mut()
            .find(|c| c.owner == count.owner && c.track == count.track)
        {
            Some(existing) => {
                if existing != &count {
                    changed_native_owners.insert(count.owner.clone());
                }
                listening_totals::merge(existing, &count);
                existing.count = existing.count.max(count.count);
                existing.completed_count = existing.completed_count.max(count.completed_count);
                existing.last_played = existing.last_played.max(count.last_played);
            }
            None => {
                if previous_native_owners.contains(&count.owner) && count.native_count != Some(0) {
                    changed_native_owners.insert(count.owner.clone());
                }
                into.counts.push(count);
            }
        }
    }

    let received_at = crate::clock::now_seconds();
    listening_totals::retire_imported(into, &changed_native_tracks);
    for owner in changed_native_owners {
        listening_buckets::invalidate_import(into, &owner, received_at);
    }
    listening_buckets::merge(
        into,
        incoming.native_buckets,
        incoming.native_coverage,
        received_at,
    );

    collections::merge(into, incoming.collections, &mut report);
    // A decision has no versions to arbitrate: it was taken or it was not, so
    // importing the same backup twice must not file it twice.
    for aside in incoming.set_aside {
        let known = into.set_aside.iter().any(|a| {
            a.owner == aside.owner
                && crate::musicbrainz::same_id(&a.release_group, &aside.release_group)
        });
        if !known {
            into.set_aside.push(aside);
            report.added += 1;
        }
    }
    // Same rule, and the same reason: a merge was stated or it was not.
    // Keyed on the spelling that gives way alone, not on the pair — two rows
    // filing `o osbourne` under two different artists is not a statement said
    // twice, it is a contradiction, and the one already on this disk wins
    // because taking it back is one command and finding it is not.
    for same in incoming.same_artist {
        let known = into
            .same_artist
            .iter()
            .any(|m| m.owner == same.owner && m.spelling == same.spelling);
        if !known {
            into.same_artist.push(same);
            report.added += 1;
        }
    }
    for path in incoming.split_films {
        if crate::film_chapters::set(&mut into.split_films, &path, true) {
            report.added += 1;
        }
    }
    for name in incoming.disc_names {
        if !into.disc_names.iter().any(|row| row.track == name.track) {
            into.disc_names.push(name);
            report.added += 1;
        }
    }
    report
}

#[cfg(test)]
#[path = "user_test_support.rs"]
mod test_support;

#[cfg(test)]
#[path = "user_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "user_history_tests.rs"]
mod history_tests;
