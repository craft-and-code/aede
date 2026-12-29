//! What other sources say about the library.
//!
//! The catalog holds what the files say. [`crate::user`] holds what the user
//! says. This holds what somebody else says — MusicBrainz first, a plugin
//! later — and it is a third store rather than a column in either of the other
//! two, for reasons written out in `docs/design/attribution.md`.
//!
//! The rule the whole module exists to enforce: **a fetched value sits beside
//! the tag, never on top of it.** Writing a fetched genre into the catalog's
//! `genre` would cost three things at once — saying where the value came from,
//! noticing that the source and the tag differ, and undoing it — and it would
//! not even survive, because a scan rebuilds the catalog from the files.
//!
//! Nothing here touches the network. This is the receptacle; filling it from
//! MusicBrainz is a later step, and the layer is testable without a single
//! request.

use crate::graph::RelationRef;
use crate::json::Json;
use crate::model::{Catalog, CreditAttribute, EntityKind, Id, Release};
use crate::user::EntityRef;
use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

/// Version of the `sources.json` document this build writes. Version 1 is
/// accepted as the review-free predecessor and migrated on the next save.
pub const SOURCES_FORMAT_VERSION: u32 = 2;

/// Name of the file, inside the data folder that holds the catalog.
pub const SOURCES_FILE: &str = "sources.json";

/// The source name MusicBrainz records carry.
pub const MUSICBRAINZ: &str = "musicbrainz";
/// Names set by the catalogue administrator, independent of source audio tags.
pub const ARTIST_DISPLAY: &str = "aede-artist-display";

// --------------------------------------------------------------------------
// How firmly a record is attached
// --------------------------------------------------------------------------

/// How the record was attached to the entity it describes.
///
/// Kept because the roadmap's rule for M1 is that a file matched to a release
/// approximately is never treated as certain. A value reached by asking for a
/// known identifier and a value reached by guessing from a name are different
/// claims, and a layer that stored them identically could not offer the
/// review that makes an approximate match acceptable in the first place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confidence {
    /// The source was asked about this exact thing, by identifier.
    Identified,
    /// Reached by matching names and metadata, scored from 0 to 100.
    Matched(u8),
}

impl Confidence {
    /// A matched confidence, with the score bounded to 0–100.
    ///
    /// Bounded here rather than trusted from the caller: a score above 100
    /// would print as one and sort above a certainty, which is exactly the
    /// confusion this type exists to prevent.
    pub fn matched(score: u8) -> Confidence {
        Confidence::Matched(score.min(100))
    }

    /// `true` when the record was reached by identifier rather than by guess.
    pub fn is_certain(self) -> bool {
        matches!(self, Confidence::Identified)
    }
}

/// A user's explicit decision about one external identity claim.
///
/// This is deliberately separate from [`Confidence`]. Confidence says how a
/// service found the candidate; a review says whether the library owner chose
/// to trust that candidate. Accepting a 92% name match must not rewrite history
/// and pretend it was an identifier lookup, while rejecting an exact lookup
/// that conflicts with a local tag must remain possible too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewDecision {
    /// The source claim may participate in graph traversal.
    Accepted,
    /// The source claim remains visible evidence but must not become a link.
    Rejected,
}

/// One durable review decision, bound to the exact claim that was reviewed.
///
/// `source_id` is part of the identity on purpose. If a later fetch proposes a
/// different MusicBrainz object, the old answer cannot silently approve it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceReview {
    /// Stable entity reference, independent of catalog vector positions.
    pub entity: EntityRef,
    /// Service that made the claim.
    pub source: String,
    /// Identifier that was accepted or rejected.
    pub source_id: Option<String>,
    /// The explicit choice.
    pub decision: ReviewDecision,
    /// Time at which the choice was made.
    pub reviewed_at: u64,
}

/// Why a current source record needs a human decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReviewReason {
    /// A name, metadata or fingerprint match rather than an identifier lookup.
    Approximate {
        /// Score supplied by the matching process.
        score: u8,
    },
    /// An exact MusicBrainz lookup contradicts the identifier in local tags.
    IdentityConflict {
        /// Identifier explicitly carried by the local catalog.
        local_id: String,
        /// Different identifier asserted by MusicBrainz.
        sourced_id: String,
    },
    /// A previous decision is retained although a newer fetch no longer needs
    /// human help. It remains listed with `--all` so it can still be undone.
    PriorDecision,
}

/// One reviewable claim as presented by the quality-resolution workflow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewItem {
    /// Stable short selector accepted by `aede review`.
    pub id: String,
    /// Local entity the claim is attached to.
    pub entity: EntityRef,
    /// Service that made the claim.
    pub source: String,
    /// Identifier under review.
    pub source_id: Option<String>,
    /// Why automatic traversal is unsafe.
    pub reason: ReviewReason,
    /// Existing decision, absent while the item is pending.
    pub decision: Option<ReviewDecision>,
    /// When the existing decision was made.
    pub reviewed_at: Option<u64>,
}

// --------------------------------------------------------------------------
// What a source says
// --------------------------------------------------------------------------

/// A piece of prose taken from somewhere, with what its licence obliges.
///
/// **One value, not four fields.** Wikipedia is CC BY-SA: the text may be
/// reused, and attribution has to travel with it. A `text` field beside a
/// separate optional `url` would make it possible — and therefore eventually
/// certain — to hold the words without the credit: one code path that fills
/// the first and forgets the second, one export that copies one and not the
/// other, and the project is quietly out of compliance.
///
/// So they are the same value. There is no way to store the sentence without
/// storing where it came from, in which language, and under what terms,
/// because the type does not offer one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prose {
    /// The words themselves.
    pub text: String,
    /// The page they came from, which is the attribution a reader can follow.
    pub url: String,
    /// Language code of that page, so a reader knows what they are getting.
    pub lang: String,
    /// The licence, named as the source names it — `CC BY-SA 4.0`.
    ///
    /// **Stored per record, not looked up from a constant.** It is the same
    /// string for every Wikipedia article today, so carrying a copy on each row
    /// looks like waste — about twenty-four bytes, ten kilobytes over a large
    /// library. It buys two things that a constant read at display time cannot.
    ///
    /// It is a **fact about the fetch**, like [`SourceRecord::fetched_at`]: it
    /// says what these words were taken under, not what the current build
    /// believes they would be taken under now. Wikimedia has already moved once
    /// — CC BY-SA 3.0 to 4.0 — and with a constant that upgrade silently
    /// relabels every paragraph fetched before it.
    ///
    /// And `Prose` is not Wikipedia's. It is prose with its terms, so the next
    /// source of a biography — a plugin, a label, a discography site under
    /// quite different terms — files it in this same field, and the record says
    /// which. Moving the licence out to the source that usually supplies it
    /// would make the second source a special case of the first.
    pub licence: String,
}

impl Prose {
    /// Whether a legacy snapshot still has prose and all its attribution fields.
    pub fn is_usable(&self) -> bool {
        [&self.text, &self.url, &self.lang, &self.licence]
            .into_iter()
            .all(|value| !value.trim().is_empty())
    }

    /// The line that has to appear wherever the text does.
    ///
    /// The **language is named**, and that is not decoration. This text is
    /// fetched in one language and kept in one language, so a reader who wanted
    /// French and is reading English has no way to tell whether their
    /// preference was ignored, whether the article does not exist in French, or
    /// whether the prose was fetched before they expressed a preference at all.
    /// The field was stored from the first version and displayed nowhere — the
    /// same dead end `source_id` and the fingerprints had. Now the screen says
    /// which language it is, and the way to ask for another is one line below.
    pub fn credit(&self) -> String {
        format!("{} — in {} — {}", self.url, self.lang, self.licence)
    }
}

/// A picture of an artist, as a source answered it.
///
/// Just the address, deliberately as thin as [`Prose`] is thick. `Prose`
/// cannot exist without stating the page, the language and the licence
/// because the words cannot be shown without them; a picture is written to
/// disk as a file and shown as one, and the file itself is what a viewer
/// looks at — the record here exists only so that `fetch --portraits` does
/// not ask the same question of the same artist on every run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    /// Where the image was downloaded from.
    pub url: String,
}

/// What a source says about one artist.
///
/// Every field is optional: a source may not hold it, and an empty answer is
/// not an error. None of these have a tag counterpart — there is no widely
/// used tag for an artist's country — so this is knowledge the files simply
/// do not carry, rather than a second opinion about something they do.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ArtistFacts {
    /// An artist MBID whose exact lookup confirmed this canonical source ID.
    ///
    /// Set by the lookup orchestrator when MusicBrainz redirects a merged ID.
    /// It preserves that verified alias without replacing the canonical ID in
    /// `SourceRecord::source_id`. Absent on legacy snapshots; name searches
    /// never establish this evidence.
    pub lookup_mbid: Option<String>,
    /// A full MusicBrainz lookup checked relationships, including a confirmed absence of URLs.
    pub relationships_complete: bool,
    /// Country or area of origin, as the source names it.
    pub area: Option<String>,
    /// The same country as a two-letter code, when the source gives one.
    ///
    /// Kept **beside** the name rather than instead of it, because the source
    /// states both and they answer different needs: `area` is what a reader
    /// sees, the code is what they can type. It used to be read only as a
    /// fallback for a missing name and otherwise dropped — a fact the source
    /// had stated, thrown away because another field happened to be filled.
    ///
    /// ISO 3166-1 alpha-2, so the United Kingdom is `GB` and not `UK`.
    pub country_code: Option<String>,
    /// Formation date: a year, or a fuller date when the source has one.
    pub began: Option<String>,
    /// When it ended, for a group that has.
    pub ended: Option<String>,
    /// Whether it is still going, when the source says so.
    ///
    /// Distinct from [`ArtistFacts::ended`] being absent, and the distinction
    /// is the whole point: a band with no end date may be one that never
    /// stopped, or one nobody has filled in. `Some(true)` is an answer,
    /// `None` is a silence, and a reader shown the same thing for both learns
    /// nothing.
    pub active: Option<bool>,
    /// `person`, `group`, `orchestra`, `choir`… as the source classifies it.
    pub kind: Option<String>,
    /// The short phrase a source uses to tell two same-named artists apart —
    /// "US industrial metal band", "UK folk singer", and sometimes something
    /// as unhelpful as "the band".
    ///
    /// **Not a description**, and it must not be labelled as one: it exists to
    /// separate two entries that share a name, so it is written against
    /// whatever the other entry is. Shown as a note for that reason.
    pub disambiguation: Option<String>,
    /// Genres, as the source's editors voted them, most agreed first.
    ///
    /// Beside the genre tag rather than over it: what a crowd calls a record
    /// and what its tags call it are two answers, and the second is the one
    /// the user chose to write.
    pub genres: Vec<String>,
    /// Other names the same artist is known by.
    pub aliases: Vec<String>,
    /// Optional spelling used for alphabetical ordering.
    pub sort_name: Option<String>,
    /// Wikidata entity page, when the source links to one.
    ///
    /// The one link that leads somewhere else: Wikidata is how a real article
    /// is reached in the reader's own language, so it is stored under its own
    /// name rather than lost in a list of URLs.
    pub wikidata: Option<String>,
    /// Discogs page, when the source links to one.
    pub discogs: Option<String>,
    /// The artist's own site, when they have one the source knows about.
    pub homepage: Option<String>,
    /// A few sentences about the artist, with the attribution its licence
    /// requires — see [`Prose`].
    ///
    /// MusicBrainz never fills this: it holds identifiers and relationships,
    /// not prose. It comes from an encyclopaedia, and it is stored as one
    /// inseparable value for the reason written on the type.
    pub summary: Option<Prose>,
    /// Completed Wikipedia language preference, including a fallback or an empty answer.
    /// Empty on legacy records; this is cache context, not biographical content.
    pub summary_languages: Vec<String>,
    /// Every record the source credits to this artist — see [`KnownRelease`].
    ///
    /// **On the artist, and deliberately not on the releases.** A release key
    /// is `artist|title|folder`, and an album you do not own has no folder, so
    /// a record you are missing cannot be an entity of this layer at all. It is
    /// instead a fact *about the artist*: "MusicBrainz credits fourteen albums
    /// to this name".
    ///
    /// Which of them are missing from the shelf is then **derived on read**, by
    /// comparing that list with the catalog — the same rule the whole layer
    /// follows for agreement with a tag. Storing "missing" would go stale the
    /// moment the album is bought, and the catalog would hold a claim it had
    /// stopped being able to justify.
    pub discography: Vec<KnownRelease>,
    /// When a complete discography browse succeeded, including an empty answer.
    ///
    /// Unix seconds, set only after every page was received and validated.
    /// Absent on older documents and artist lookups that never browsed release
    /// groups. A legacy nonempty list remains reusable without this optional
    /// field; an empty list needs it to distinguish an answer from no request.
    /// An artist lookup must preserve it only while the artist ID stays the same.
    pub discography_fetched_at: Option<u64>,
    /// Who played in this band, or which bands this person played in — see
    /// [`Membership`].
    ///
    /// One list, not two, because MusicBrainz states **one** relation and the
    /// two readings are the same fact seen from either end. Splitting it here
    /// would mean deciding at write time which question a reader was going to
    /// ask, and getting it wrong for a person who is both — a soloist with a
    /// backing band under their own name is exactly that.
    pub members: Vec<Membership>,
    /// A picture of the artist, when a source holds an address for one — see
    /// [`Picture`].
    ///
    /// The address, never the bytes. The image itself is written to disk —
    /// beside the music when one folder holds every album of theirs, an
    /// `assets/` folder otherwise — and rediscovered from there, the same way
    /// `cover.jpg` is never registered anywhere either. What is kept here is
    /// only the fact that a source was asked and what it answered, so a later
    /// run does not ask again for nothing: see `fetch --portraits`.
    pub portrait: Option<Picture>,
    /// The artist's logo, when a source holds an address for one — see
    /// [`Picture`].
    ///
    /// Same shape and same reason as [`ArtistFacts::portrait`]: the address
    /// only, written to disk and rediscovered from there, kept here so a
    /// later run does not ask again for nothing: see `fetch --logos`.
    pub logo: Option<Picture>,
}

impl ArtistFacts {
    /// Whether a completed discography answer is cached, even when it is empty.
    ///
    /// Nonempty legacy lists remain cached without a completion timestamp.
    pub fn discography_is_cached(&self) -> bool {
        self.discography_fetched_at.is_some() || !self.discography.is_empty()
    }

    /// The line-up: everyone the source says played in **this** artist.
    pub fn line_up(&self) -> impl Iterator<Item = &Membership> {
        self.members.iter().filter(|m| m.side == Side::Player)
    }

    /// The other way round: the bands **this** artist played in.
    pub fn bands(&self) -> impl Iterator<Item = &Membership> {
        self.members.iter().filter(|m| m.side == Side::Group)
    }

    /// Who the source places in this band in a given year, and how many
    /// members it cannot place at all.
    ///
    /// **This is the whole reason the dates are worth fetching**: a line-up is
    /// a fact about an artist, an album is a fact about a year, and crossing
    /// them answers the question a listener actually asks — who was in the band
    /// when this record came out.
    ///
    /// Derived when read, never stored. A stored line-up would be a claim the
    /// catalog had stopped being able to justify the moment either side
    /// changed, and it is the same rule the missing-albums list already
    /// follows.
    ///
    /// A row is placed only when the source's own dates put it there: an
    /// undated membership, or one the source says has ended without saying
    /// when, is **counted rather than shown**. Including it would put a
    /// musician on a record they may not be on, which is the one mistake here
    /// that matters; dropping it in silence would be a filter the reader
    /// cannot see.
    /// Musicians already placed by one period are counted once even when other
    /// periods are uncertain or overlap the same year.
    pub fn line_up_in(&self, year: u32) -> (Vec<&Membership>, usize) {
        let mut placed = Vec::new();
        let mut placed_ids = BTreeSet::new();
        let mut undated = BTreeSet::new();
        for member in self.line_up() {
            let key = if member.mbid.is_empty() {
                (false, Cow::Borrowed(member.name.as_str()))
            } else {
                (true, crate::musicbrainz::id_key(&member.mbid))
            };
            match member.covers(year) {
                Some(true) => {
                    if placed_ids.insert(key) {
                        placed.push(member);
                    }
                }
                Some(false) => {}
                None => {
                    undated.insert(key);
                }
            }
        }
        (placed, undated.difference(&placed_ids).count())
    }
}

/// Which end of a membership the named artist is.
///
/// A membership is one relation between two artists, and MusicBrainz returns
/// it on both of them with a direction. Losing that direction is not a cosmetic
/// mistake: it puts Judas Priest in the list of Ozzy Osbourne's members.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// The named artist played **in** the artist this record describes, which
    /// therefore is a band.
    Player,
    /// The named artist **is** the band, and the artist this record describes
    /// played in it.
    Group,
}

/// One spell in a band, as a source dates it.
///
/// **A person can appear twice**, and the second row is not a duplicate: Ozzy
/// Osbourne was in Black Sabbath from 1968 to 1979 and again from 1997, and a
/// list that folded the two into one span would claim he was there in 1985.
/// MusicBrainz states them as two relations and they are kept as two rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Membership {
    /// MusicBrainz relationship row identifier, when exposed.
    pub relation_id: Option<String>,
    /// Stable MusicBrainz relationship type identifier.
    pub role_id: Option<String>,
    /// Direction exactly as returned by MusicBrainz.
    pub direction: Option<String>,
    /// The other artist's MusicBrainz identifier, which is what makes a later
    /// fetch about them an update rather than a second opinion.
    pub mbid: String,
    /// The other artist's name, as the source spells it.
    pub name: String,
    /// Exact spelling used for the related artist in this relationship.
    pub credited_as: Option<String>,
    /// Which end of the relation that name is — see [`Side`].
    pub side: Side,
    /// How the source names the relationship, in its own words: `member of
    /// band`, `instrumental supporting musician`.
    ///
    /// Kept verbatim and shown verbatim, the same rule
    /// [`KnownRelease::stated_type`] follows. The two are not the same fact — a
    /// founding member and a guitarist hired for one tour are both on a record
    /// and only one of them was in the band — and paraphrasing them into one
    /// word would throw away the distinction MusicBrainz took the trouble to
    /// draw.
    pub kind: String,
    /// What the source lists against the relationship.
    ///
    /// **Not "instruments", although most of them are.** Measured on a real
    /// answer: Judas Priest's line-up carries `["guitar family", "original"]`
    /// on one row, where `original` marks an original member and is not an
    /// instrument at all. Calling this field `instruments` would put a lie in
    /// a column header, so it carries the source's own word and its own
    /// values.
    pub attributes: Vec<String>,
    /// When it started: a year, or a fuller date when the source has one.
    pub began: Option<String>,
    /// When it stopped.
    pub ended: Option<String>,
    /// Whether the source says it is over.
    ///
    /// The same distinction [`ArtistFacts::active`] draws, and it matters more
    /// here: a membership with no end date may be a current one or one nobody
    /// has filled in, and printing "1968–" for both tells the reader something
    /// the source never said. `Some(false)` is "still in the band".
    pub over: Option<bool>,
}

impl Membership {
    /// Whether this membership was running in a given year: `Some(true)`,
    /// `Some(false)`, or `None` where the source's dates cannot say.
    ///
    /// Either readable boundary can rule out a year. Presence requires a
    /// readable start and either a readable end or an explicitly ongoing
    /// membership with no end date supplied.
    pub fn covers(&self, year: u32) -> Option<bool> {
        let started = self.began.as_deref().and_then(musicbrainz_date_year);
        let stopped = self.ended.as_deref().and_then(musicbrainz_date_year);
        if let (Some(began), Some(ended), Some(_), Some(_)) =
            (&self.began, &self.ended, started, stopped)
        {
            // Partial dates only contradict one another at their shared precision.
            let precision = began.len().min(ended.len());
            if ended[..precision] < began[..precision] {
                return None;
            }
        }
        if started.is_some_and(|start| start > year) || stopped.is_some_and(|stop| stop < year) {
            return Some(false);
        }
        started?;
        // An unreadable supplied end cannot establish an ongoing membership.
        (stopped.is_some() || (self.ended.is_none() && self.over == Some(false))).then_some(true)
    }

    /// The years as a reader recognises them: `1968–1979`, `1968–` for a
    /// current member, `1968` where the source only knows a start and does not
    /// say whether it ended.
    ///
    /// **Never invents an end.** A dash trailing into nothing is a claim that
    /// the membership is still going, and it is one MusicBrainz makes with
    /// `ended: false` rather than with a missing date.
    pub fn years(&self) -> String {
        let began = self.began.as_deref().unwrap_or("");
        match (&self.ended, self.over) {
            (Some(end), _) => format!("{began}–{end}"),
            (None, Some(false)) => format!("{began}–"),
            // Said to be over, with no date for it: the reader is told that
            // much rather than being shown an open range that would be wrong.
            (None, Some(true)) => format!("{began}–?"),
            (None, None) => began.to_string(),
        }
    }
}

/// The year of a readable full or partial MusicBrainz date.
fn musicbrainz_date_year(date: &str) -> Option<u32> {
    let digits = date.get(..4)?;
    if !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let year = digits.parse::<u32>().ok()?;
    let valid = match date.as_bytes() {
        [_, _, _, _] => true,
        [_, _, _, _, b'-', b'0', b'1'..=b'9'] | [_, _, _, _, b'-', b'1', b'0'..=b'2'] => true,
        [
            _,
            _,
            _,
            _,
            b'-',
            b'0'..=b'9',
            b'0'..=b'9',
            b'-',
            b'0'..=b'9',
            b'0'..=b'9',
        ] => date.parse::<jiff::civil::Date>().is_ok(),
        _ => false,
    };
    (valid && year != 0).then_some(year)
}

/// One record a source credits to an artist, whether or not you own it.
///
/// Enough to recognise it and to show it: the identifier that makes a second
/// fetch an update, the title, when it first appeared, and what kind of record
/// it is. Not a [`ReleaseFacts`], which is what a source says about an album
/// *in the catalog* — this is a name on a list, and the difference matters:
/// one is attached to files, the other is precisely the one that is not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownRelease {
    /// Release-group identifier, which is what the catalog's own
    /// `release_group_mbid` can be compared against without guessing.
    pub mbid: String,
    /// Title as the source spells it.
    pub title: String,
    /// When the album first appeared — the year a reader recognises it by.
    pub first_released: Option<String>,
    /// Album, Single, EP, Broadcast, Other.
    pub primary_type: Option<String>,
    /// Compilation, Soundtrack, Live, Remix, Demo…
    pub secondary_types: Vec<String>,
}

impl KnownRelease {
    /// Validate supplied types without turning unreadable classification into a studio album.
    /// Missing legacy fields and unknown future type names remain admissible.
    pub(crate) fn readable_types(primary: Option<&Json>, secondary: Option<&Json>) -> bool {
        primary.is_none_or(|value| matches!(value, Json::Null | Json::Str(_)))
            && secondary.is_none_or(|value| {
                value.as_arr().is_some_and(|types| {
                    types
                        .iter()
                        .all(|value| value.as_str().is_some_and(|name| !name.trim().is_empty()))
                })
            })
    }

    /// `true` for a studio album: primary type Album, and nothing else.
    ///
    /// The filter that makes a completeness report readable rather than a wall.
    /// A discography holds every single, every live recording, every
    /// compilation somebody assembled, and reporting all of them as *missing*
    /// would be true and useless — nobody's shelf holds every single ever
    /// pressed, and a report that is mostly noise is a report nobody opens.
    ///
    /// Applied here, on what came back, rather than trusted to the request: a
    /// server-side filter narrows what travels, but only this decides what is
    /// shown, so a parameter the service ignores costs bandwidth and not
    /// correctness.
    pub fn is_studio_album(&self) -> bool {
        self.primary_type.as_deref() == Some("Album") && self.secondary_types.is_empty()
    }

    /// What the source calls this record, in the source's own words.
    ///
    /// For a report that has left something out to be able to say **why**. The
    /// words are MusicBrainz's — `Album · Live`, `Single`, `Album · Compilation`
    /// — rather than a vocabulary of our own, because the reader's next move is
    /// often to go and correct the type on the page where it is set, and a
    /// paraphrase would send them looking for a word that is not written there.
    ///
    /// A record nobody has typed at all says so: it is not a studio album
    /// either, and having no type is exactly why it was left out.
    pub fn stated_type(&self) -> String {
        let mut parts: Vec<&str> = Vec::new();
        if let Some(primary) = &self.primary_type {
            parts.push(primary);
        }
        parts.extend(self.secondary_types.iter().map(String::as_str));
        match parts.is_empty() {
            true => "no type".to_string(),
            false => parts.join(" · "),
        }
    }

    /// The year, for a date that may be a year, a month or a full date.
    pub fn year(&self) -> Option<&str> {
        let date = self.first_released.as_deref()?;
        musicbrainz_date_year(date)?;
        date.get(..4)
    }
}

/// What a source says about one release.
///
/// Unlike the artist fields, these do have tag counterparts — Picard writes
/// `RELEASETYPE`, `DATE` and `LABEL` — which is what makes a release the place
/// where agreement and disagreement can actually be observed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReleaseFacts {
    /// Release-group MBID whose exact lookup confirmed the canonical source ID.
    /// Edition lookups never establish this alias. Optional on legacy snapshots;
    /// it preserves identity through a merge without replacing the local tag.
    pub lookup_mbid: Option<String>,
    /// Album, Single, EP, Broadcast, Other — the release group's primary type.
    pub primary_type: Option<String>,
    /// Compilation, Soundtrack, Live, Remix, Demo… any number of them.
    pub secondary_types: Vec<String>,
    /// First release date of the group, which is not the date of this edition:
    /// a 2011 remaster of a 1973 album was first released in 1973.
    pub first_released: Option<String>,
    /// Label, as the source names it.
    pub label: Option<String>,
    /// The label's own MusicBrainz identifier, when the same answer carried
    /// one.
    ///
    /// Kept beside the name rather than instead of it, the same choice
    /// [`ArtistFacts::country_code`] makes beside [`ArtistFacts::area`]: the
    /// source states both, and a reader who only wants to see the label reads
    /// the name, while `fetch --labels` reads the identifier. Read from the
    /// very `label-info` entry the name came from — never from a different
    /// one — so a release crediting several labels is never misattributed.
    /// Never from a tag: no widely used tag carries a label's MusicBrainz
    /// identifier, so this can only ever come from a release lookup, unlike
    /// every other `mbid` in [`crate::model`].
    pub label_mbid: Option<String>,
    /// Address of the front image, when a source holds one.
    ///
    /// The address rather than the picture: a catalog is a description of a
    /// library, and megabytes of artwork inside `sources.json` would make every
    /// load of it slower for something that belongs beside the music. The image
    /// is written into the album's folder, where the next scan discovers it
    /// exactly as it would one the user put there.
    ///
    /// Kept so that "asked, and there is a cover" can be told from "asked, and
    /// there is none" — the distinction this whole layer exists for — and so
    /// that a second run costs nothing.
    pub cover_art: Option<String>,
    /// Canonical edition returned for these relationships, absent for a group search.
    pub edition_mbid: Option<String>,
    /// Exact edition selector confirmed by a redirected lookup. This is separate
    /// from the release-group alias and absent from legacy snapshots.
    pub edition_lookup_mbid: Option<String>,
    /// Artist relationships on this edition, never on the release group.
    pub credits: Vec<CreditLink>,
    /// Distinguishes an empty lookup from an edition never queried for credits.
    pub relationships_complete: bool,
}

/// What a source says, for one kind of entity.
///
/// An enum rather than a flat bag of `(field, value)` strings: the display,
/// the query grammar and `doctor` all have to know what a field *means*, and a
/// generic bag pushes that knowledge into string literals scattered through
/// the program. [`crate::analysis::FileAnalysis`] made the same choice.
///
/// # The two variants are not the same size, on purpose
///
/// An artist carries twelve fields, one of them a paragraph; a release carries
/// four. Clippy points out that a `Facts` is therefore as large as its larger
/// variant, and the usual remedy is to box that one. It is the wrong remedy
/// here: artist records are the majority of this layer, so boxing them puts a
/// heap allocation and a pointer chase on the common path in order to shrink
/// the rare one. The whole store is a few hundred rows of a few hundred bytes
/// — under a hundred kilobytes — and it is read once at start-up.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Facts {
    /// About an artist.
    Artist(ArtistFacts),
    /// About a release.
    Release(ReleaseFacts),
    /// About one recorded performance, identified by its sound.
    Track(TrackFacts),
    /// About a record label, including attributed prose when available.
    Label(LabelFacts),
}

impl Facts {
    /// The kind of entity these facts can describe.
    ///
    /// This is what makes a record's entity kind and its contents impossible
    /// to contradict each other: the kind is derived from the facts rather
    /// than stored beside them.
    pub fn kind(&self) -> EntityKind {
        match self {
            Facts::Artist(_) => EntityKind::Artist,
            Facts::Release(_) => EntityKind::Release,
            Facts::Track(_) => EntityKind::Track,
            Facts::Label(_) => EntityKind::Label,
        }
    }

    /// `true` when the source answered but said nothing at all.
    ///
    /// Distinct from having no record: "asked, and it holds nothing about
    /// this" and "never asked" are two different states, and the whole layer
    /// exists to keep them apart.
    pub fn is_empty(&self) -> bool {
        match self {
            Facts::Artist(a) => {
                a == &ArtistFacts {
                    summary_languages: a.summary_languages.clone(),
                    ..Default::default()
                }
            }
            Facts::Release(r) => r == &ReleaseFacts::default(),
            Facts::Track(t) => t == &TrackFacts::default(),
            Facts::Label(l) => {
                l == &LabelFacts {
                    summary_languages: l.summary_languages.clone(),
                    ..Default::default()
                }
            }
        }
    }
}

/// What external sources say about a label already known by name.
///
/// MusicBrainz supplies the identifier and may link to Wikidata, which can
/// lead to a credited Wikipedia summary. The identifier itself lives in
/// [`SourceRecord::source_id`], the same place every other MusicBrainz
/// identifier in this layer lives. An optional verified lookup alias can be
/// retained in its facts without replacing the canonical identity. A record
/// with no fields still means "asked, and this MBID answered".
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LabelFacts {
    /// Label MBID whose exact lookup confirmed this canonical source ID.
    /// Optional on older snapshots; it never upgrades a name-search score.
    pub lookup_mbid: Option<String>,
    /// Wikidata link supplied by a MusicBrainz label lookup.
    pub wikidata: Option<String>,
    /// Discogs page supplied by a MusicBrainz label lookup.
    pub discogs: Option<String>,
    /// Credited prose reached through that Wikidata link.
    pub summary: Option<Prose>,
    /// Completed Wikipedia language preference, including a fallback or an empty answer.
    /// Empty on legacy records; this is cache context, not biographical content.
    pub summary_languages: Vec<String>,
    /// Original Discogs markup, so an unchanged profile can reuse resolved
    /// label names without repeating every linked-label lookup.
    pub summary_markup: Option<String>,
    /// The label's logo, when Fanart.tv supplied one.
    pub logo: Option<Picture>,
}

/// What a source says about one recorded performance.
///
/// **A recording, not a release.** AcoustID answers what is *playing*, and the
/// same performance sits on the original album, the compilation and the
/// deluxe reissue alike — so this identifies the track and says nothing about
/// which pressing the file was ripped from, which the tags answer better.
///
/// AcoustID records arrive as [`Confidence::Matched`]: a fingerprint match is
/// a strong guess and is wrong in ways that are easy to picture — two
/// masterings of one recording fingerprint alike, and a very short or silent
/// track matches a great deal. A later MusicBrainz identifier lookup is
/// [`Confidence::Identified`] and can add relationship evidence to the same
/// source record without turning it into a local tag.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrackFacts {
    /// The MusicBrainz recording identifier the source named.
    pub recording: Option<String>,
    /// Opaque AcoustID request-cache key for the measured fingerprint and duration.
    /// Missing legacy context is confirmed on the next explicit acoustic pass.
    pub acoustid_query: Option<String>,
    /// How sure the source said it was, as a percentage.
    ///
    /// Rounded on the way in, from the fraction the service states. A
    /// stored float compares badly — two records that are the same answer
    /// would not be equal — and the difference between 98.12 % and 98 % is
    /// one nobody acts on. What a reader wants is a number to put beside a
    /// tag.
    pub score: Option<u8>,
    /// The title, as the source spells it.
    pub title: Option<String>,
    /// The artists credited, in the order given.
    pub artists: Vec<String>,
    /// One release group the recording appears on, when the source named one.
    pub album: Option<String>,
    /// Compositions MusicBrainz explicitly says this recording realizes.
    ///
    /// Kept as source evidence rather than copied into the catalog: the same
    /// recording may be linked to several works (for example a medley), and a
    /// later reconciliation must be able to show exactly who made each claim.
    pub works: Vec<WorkLink>,
    /// Credits attached directly to the recorded performance.
    pub credits: Vec<CreditLink>,
    /// Whether the recording relationship lookup completed, including when it
    /// returned no work or credit. This distinguishes “nothing there” from an
    /// older record that has never been asked for rich relationships.
    pub relationships_complete: bool,
    /// Recording selector whose completed lookup confirmed this identity.
    ///
    /// A merged MusicBrainz ID can return a different canonical `recording`.
    /// Keeping the question separately lets a corrected local ID reopen the
    /// lookup without repeatedly requesting unchanged aliases. Refreshing the
    /// same canonical recording retains an earlier verified alias. Legacy
    /// receipts use their source identifier until the next successful lookup.
    /// A completed MusicBrainz snapshot with a consistent canonical recording
    /// can also establish this alias during identity checks, without overriding
    /// its confidence or explicit review.
    pub relationships_for: Option<String>,
}

/// One artist relationship asserted by MusicBrainz.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreditLink {
    /// Relationship row identifier, when the web service exposes it.
    pub relation_id: Option<String>,
    /// Stable identifier of the relationship type.
    pub role_id: Option<String>,
    /// Human-readable relationship type: performer, producer, composer…
    pub role: String,
    /// Direction of the MusicBrainz relationship from the queried entity.
    pub direction: Option<String>,
    /// MusicBrainz artist identifier.
    pub artist_mbid: String,
    /// Canonical artist name returned by MusicBrainz.
    pub artist_name: String,
    /// Name under which the artist was actually credited.
    pub credited_as: Option<String>,
    /// Instruments, qualifiers and other relationship attributes.
    pub attributes: Vec<CreditAttribute>,
    /// Optional beginning of the relationship's validity period.
    pub began: Option<String>,
    /// Optional end of the relationship's validity period.
    pub ended: Option<String>,
    /// Whether MusicBrainz explicitly marks the relationship as ended.
    pub over: Option<bool>,
    /// Ordering key supplied by MusicBrainz.
    pub order: Option<u32>,
}

/// One work relationship asserted by a source about a recording.
///
/// The identifier is mandatory. A title is useful for a reader, but it is not
/// identity and must never be used to join two compositions.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkLink {
    /// MusicBrainz work identifier.
    pub mbid: String,
    /// Title as the source spells it.
    pub title: String,
    /// A manual work-scope container, without a recording-to-work assertion.
    /// Older snapshots and other providers retain their recording relationship.
    pub credit_only: bool,
    /// Identifier of the recording-to-work relationship, when exposed.
    pub relation_id: Option<String>,
    /// Relationship type, normally `performance`.
    pub relation_type: Option<String>,
    /// Stable identifier of the recording-to-work relationship type.
    pub relation_type_id: Option<String>,
    /// Direction of the relationship from the queried recording.
    pub direction: Option<String>,
    /// Attributes such as live, cover, instrumental, partial or medley.
    pub attributes: Vec<CreditAttribute>,
    /// Artist relationships attached to the composition itself.
    pub credits: Vec<CreditLink>,
    /// Explicitly identified containing works, such as a symphony for one movement.
    pub parents: Vec<WorkParentLink>,
}

/// One source-asserted part-of-work relationship, directed child → parent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkParentLink {
    /// Exact identity of the containing work; a matching title is insufficient.
    pub mbid: String,
    /// Title supplied for the containing work.
    pub title: String,
    /// Identifier of this exact MusicBrainz relationship.
    pub relation_id: Option<String>,
    /// Stable MusicBrainz relationship type identifier.
    pub relation_type_id: Option<String>,
    /// Direction as returned for the child work.
    pub direction: Option<String>,
    /// Qualifiers such as movement, act or part of collection.
    pub attributes: Vec<CreditAttribute>,
    /// MusicBrainz ordering key when available.
    pub order: Option<u32>,
}

/// A work relationship placed on a local recording, while retaining its source.
///
/// This is a read-only reconciliation view. It deliberately does not alter
/// [`crate::model::Catalog`]: a scan rebuilds that catalog from local files,
/// whereas a source claim must remain attributable, reviewable and removable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourcedWorkLink {
    /// The local recording the source record is attached to through its track.
    pub recording_id: Id,
    /// The composition MusicBrainz linked to that recording.
    pub work: WorkLink,
    /// The service making the assertion.
    pub source: String,
    /// How firmly the source record was attached to the local file.
    pub confidence: Confidence,
    /// Explicit review decision, when the owner made one.
    pub review: Option<ReviewDecision>,
    /// Whether this claim is safe to traverse after confidence, conflicts and
    /// the explicit review have all been considered.
    pub trusted: bool,
    /// When the assertion was fetched.
    pub fetched_at: u64,
}

impl SourcedWorkLink {
    /// Whether this evidence asserts that the recording performs the work.
    pub fn asserts_performance(&self) -> bool {
        recording_work_asserted(&self.source, &self.work)
    }
}

/// A sourced child → parent work assertion attached to a local recording.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourcedWorkParentLink {
    /// The local recording through which the child work was discovered.
    pub recording_id: Id,
    /// Performances of the child work to which this relationship applies.
    pub applicable_recording_ids: Arc<[Id]>,
    /// Exact identity of the child work.
    pub child_mbid: String,
    /// Title supplied for the child work.
    pub child_title: String,
    /// The containing work and the source relationship's details.
    pub parent: WorkParentLink,
    /// Service making the assertion.
    pub source: String,
    /// Firmness of the attachment to the local recording.
    pub confidence: Confidence,
    /// Explicit review decision, if one exists.
    pub review: Option<ReviewDecision>,
    /// Whether this relationship may be traversed.
    pub trusted: bool,
    /// Time at which the assertion was fetched.
    pub fetched_at: u64,
}

/// One externally described composition, grouped without losing its evidence.
///
/// A work fetched from MusicBrainz is useful for navigation before the audio
/// files carry a `MUSICBRAINZ_WORKID`, but it does not thereby become a local
/// fact. Every relationship remains available in `links`, with its source,
/// confidence and fetch date.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourcedWork {
    /// MusicBrainz work identifier; the only identity used for grouping.
    pub mbid: String,
    /// Best non-empty title supplied by the source.
    pub title: String,
    /// Recording relationships that justify this external work view.
    pub links: Vec<SourcedWorkLink>,
}

/// A rich external credit placed on a local recording or one of its works.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourcedCreditLink {
    /// Local observation host reached through the source record's track.
    pub recording_id: Id,
    /// Performances to which this credit applies, without duplicating evidence.
    pub applicable_recording_ids: Arc<[Id]>,
    /// Work carrying the credit; absent for recording-level credits.
    pub work: Option<WorkLink>,
    /// Who did what, with the relationship's own details.
    pub credit: CreditLink,
    /// Service making the assertion.
    pub source: String,
    /// Firmness of the source record's attachment to the local track.
    pub confidence: Confidence,
    /// Explicit review decision, when the owner made one.
    pub review: Option<ReviewDecision>,
    /// Whether this relationship may participate in traversal and queries.
    pub trusted: bool,
    /// The owner excluded this precise credit, without deleting the assertion.
    pub excluded: bool,
    /// Time at which this assertion was fetched.
    pub fetched_at: u64,
}

/// A credit asserted about one precise edition, not every recording on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourcedEditionCreditLink {
    /// Local edition these credits describe.
    pub release_id: Id,
    /// Artist relationship and all of its original qualifiers.
    pub credit: CreditLink,
    /// Service making the assertion.
    pub source: String,
    /// Firmness of the source record's attachment.
    pub confidence: Confidence,
    /// Explicit review of the source identity, if any.
    pub review: Option<ReviewDecision>,
    /// Whether the credit may participate in navigation and queries.
    pub trusted: bool,
    /// The owner excluded this precise credit, without deleting the assertion.
    pub excluded: bool,
    /// Time at which this assertion was fetched.
    pub fetched_at: u64,
}

/// A reversible choice about one credit relationship, not its parent record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreditExclusion {
    /// Stable relationship identity, including source and source row ID.
    pub relation: RelationRef,
    /// Time of the owner's decision.
    pub excluded_at: u64,
}

/// A dated artist-to-artist membership placed beside the canonical catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourcedMembershipLink {
    /// Local artist whose source record carried the relationship.
    pub artist_id: Id,
    /// The other endpoint when its MusicBrainz identity is also local.
    pub related_artist_id: Option<Id>,
    /// The complete source relationship, including side, dates and attributes.
    pub membership: Membership,
    /// Service making the assertion.
    pub source: String,
    /// Firmness of the source record's attachment to the local artist.
    pub confidence: Confidence,
    /// Explicit review decision, when the owner made one.
    pub review: Option<ReviewDecision>,
    /// Whether this relationship may participate in traversal.
    pub trusted: bool,
    /// Time at which this assertion was fetched.
    pub fetched_at: u64,
}

/// A MusicBrainz identity evidence record placed on its local label.
///
/// Unlike a name-search match, this view contains only identifier lookups.
/// It is therefore safe for callers to use as an external identity link while
/// still keeping the source record that justifies it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourcedLabelIdentity {
    /// The local label identified by the source record.
    pub label_id: Id,
    /// MusicBrainz label identifier.
    pub mbid: String,
    /// When MusicBrainz confirmed this identity.
    pub fetched_at: u64,
}

/// Reconciliation of a label's tag identity with MusicBrainz evidence.
///
/// Nothing in this enum changes the catalog. It makes the decision explicit:
/// an identifier lookup may confirm a tag or supply a missing identity, a
/// name search is only a proposal, and two different identifiers are a
/// conflict to review rather than a winner chosen in silence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LabelIdentityResolution {
    /// Only the audio tags carry an identifier.
    Local {
        /// Identifier explicitly read from the file tags.
        mbid: String,
    },
    /// MusicBrainz identified the label and local tags had no identifier.
    Confirmed {
        /// Identifier asserted by the source.
        mbid: String,
        /// Service making the assertion.
        source: String,
        /// Time of the lookup.
        fetched_at: u64,
    },
    /// Local tags and the identified source name the same verified identity.
    Agrees {
        /// Canonical identifier, including when the tag names a verified alias.
        mbid: String,
        /// Service confirming the local value.
        source: String,
        /// Time of the lookup.
        fetched_at: u64,
    },
    /// A name search returned a candidate; it is not an identity.
    Suggested {
        /// Candidate identifier.
        mbid: String,
        /// Service returning the candidate.
        source: String,
        /// Approximate attachment score.
        confidence: Confidence,
        /// Time of the search.
        fetched_at: u64,
    },
    /// A certain source lookup contradicts the explicit local identifier.
    Conflict {
        /// Identifier read from the file tags, which remains authoritative.
        local_mbid: String,
        /// Different identifier asserted by the source.
        sourced_mbid: String,
        /// Service making the contradictory assertion.
        source: String,
        /// Time of the lookup.
        fetched_at: u64,
    },
    /// An approximate proposal or conflicting source identity was explicitly
    /// accepted without rewriting the local tag.
    Accepted {
        /// Identifier chosen for source-backed traversal.
        mbid: String,
        /// Identifier still carried by local tags, when this resolved a
        /// conflict rather than an approximate proposal.
        local_mbid: Option<String>,
        /// Service whose claim was accepted.
        source: String,
        /// Time at which the underlying source claim was fetched.
        fetched_at: u64,
        /// Time of the review.
        reviewed_at: u64,
    },
    /// A proposal or conflict was explicitly rejected; the local identifier,
    /// when present, remains the usable one.
    Rejected {
        /// Identifier retained from local tags, if one exists.
        local_mbid: Option<String>,
        /// Source identifier that was rejected.
        sourced_mbid: String,
        /// Service whose claim was rejected.
        source: String,
        /// Time of the review.
        reviewed_at: u64,
    },
}

/// One entity, as one source describes it.
///
/// The key is the entity's [`EntityRef`] key rather than a catalog id, for the
/// reason annotations use the same scheme: ids are positions that a scan
/// renumbers, and a record may describe an entity the catalog does not hold
/// yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceRecord {
    /// The [`EntityRef`] key of the entity described.
    pub key: String,
    /// Who says so: [`MUSICBRAINZ`], or the name of a plugin.
    pub source: String,
    /// The identifier that source uses — an MBID — which is what turns a
    /// second fetch into an update rather than a duplicate.
    pub source_id: Option<String>,
    /// When it was fetched, in seconds since the Unix epoch, so a value can be
    /// shown as old rather than silently trusted forever.
    pub fetched_at: u64,
    /// How firmly this is attached to the entity.
    pub confidence: Confidence,
    /// What was said.
    pub facts: Facts,
}

/// The MusicBrainz entity actually named by an album source snapshot.
///
/// Ordinary release lookups retain the release-group ID. A lookup without a
/// group retains the edition ID instead; these namespaces are not interchangeable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MusicBrainzReleaseIdentity<'a> {
    /// A release edition, retained when the lookup supplied no group identity.
    Edition(&'a str),
    /// The release group shared by the album's editions.
    ReleaseGroup(&'a str),
}

impl MusicBrainzReleaseIdentity<'_> {
    /// Resolve only the corresponding local namespace, without deciding trust.
    pub(crate) fn local_id<'a>(
        self,
        catalog: &'a crate::model::Catalog,
        release: &'a crate::model::Release,
    ) -> Option<&'a str> {
        match self {
            Self::Edition(_) => release.mbid.as_deref(),
            Self::ReleaseGroup(sourced) => {
                let local = catalog.local_release_group_mbid(release);
                if !crate::musicbrainz::valid_id(sourced)
                    || local.is_some_and(crate::musicbrainz::valid_id)
                {
                    return local;
                }
                // A malformed tag alone cannot contradict a provider UUID.
                // An established catalogue group still identifies a local grouping.
                release
                    .release_group_id
                    .and_then(|id| catalog.release_group(id))
                    .map(|group| group.mbid.as_str())
                    .filter(|id| !id.trim().is_empty())
            }
        }
    }
}

impl SourceRecord {
    /// A retained Discogs label answer that needs revalidation before displaying its facts.
    pub fn discogs_profile_needs_refresh(&self, now: u64) -> bool {
        self.source == crate::discogs::SOURCE
            && matches!(&self.facts, Facts::Label(_))
            && !crate::discogs::fresh(self.fetched_at, now)
    }

    /// Whether this record captures the same selector in its provider's namespace.
    pub fn matches_source_id(&self, id: &str) -> bool {
        same_source_id(&self.source, self.source_id.as_deref(), Some(id))
    }

    /// The reviewed claim's identifier, including a legacy recording kept only in the facts.
    pub fn review_source_id(&self) -> Option<&str> {
        self.source_id
            .as_deref()
            .or_else(|| self.musicbrainz_recording_identity())
    }

    /// Retained MusicBrainz recording identity when its two stored selectors agree.
    /// Legacy snapshots may carry only the source ID or only the recording fact;
    /// two contradictory present IDs establish neither as a reusable identity.
    /// This neither proves lookup completion nor decides confidence/review trust.
    pub fn musicbrainz_recording_identity(&self) -> Option<&str> {
        if self.source != MUSICBRAINZ {
            return None;
        }
        let Facts::Track(facts) = &self.facts else {
            return None;
        };
        match (self.source_id.as_deref(), facts.recording.as_deref()) {
            (Some(source), Some(recording)) if !crate::musicbrainz::same_id(source, recording) => {
                None
            }
            (source, recording) => source.or(recording),
        }
        .filter(|id| !id.trim().is_empty())
    }

    /// A valid exact-lookup selector confirmed by this canonical MusicBrainz claim.
    /// Legacy snapshots without query provenance establish no alias. Recording
    /// receipts must also retain a completed, consistent canonical recording.
    pub fn musicbrainz_lookup_alias(&self) -> Option<&str> {
        if self.source != MUSICBRAINZ {
            return None;
        }
        let canonical = self
            .source_id
            .as_deref()
            .filter(|id| crate::musicbrainz::valid_id(id))?;
        let alias = match &self.facts {
            Facts::Artist(facts) => facts.lookup_mbid.as_deref(),
            Facts::Label(facts) => facts.lookup_mbid.as_deref(),
            Facts::Release(facts)
                if matches!(
                    self.musicbrainz_release_identity(),
                    Some(MusicBrainzReleaseIdentity::ReleaseGroup(_))
                ) =>
            {
                facts.lookup_mbid.as_deref()
            }
            Facts::Release(facts)
                if matches!(
                    self.musicbrainz_release_identity(),
                    Some(MusicBrainzReleaseIdentity::Edition(_))
                ) && facts.relationships_complete =>
            {
                facts.edition_lookup_mbid.as_deref()
            }
            Facts::Track(facts)
                if facts.relationships_complete
                    && facts.recording.is_some()
                    && self.musicbrainz_recording_identity() == Some(canonical) =>
            {
                facts.relationships_for.as_deref()
            }
            _ => None,
        };
        alias.filter(|id| crate::musicbrainz::valid_id(id))
    }

    /// Whether retained edition facts describe this exact local edition.
    /// MusicBrainz may additionally prove one queried alias of the canonical
    /// edition; manual and other sources keep their literal scope. Neither a
    /// group alias nor missing/malformed identifiers establishes an edition.
    pub fn matches_edition(&self, id: &str) -> bool {
        let Facts::Release(facts) = &self.facts else {
            return false;
        };
        let Some(canonical) = facts
            .edition_mbid
            .as_deref()
            .filter(|id| !id.trim().is_empty())
        else {
            return false;
        };
        if id == canonical
            || (self.source == MUSICBRAINZ && crate::musicbrainz::same_id(id, canonical))
        {
            return true;
        }
        self.source == MUSICBRAINZ
            && facts.relationships_complete
            && self
                .source_id
                .as_deref()
                .is_some_and(crate::musicbrainz::valid_id)
            && crate::musicbrainz::valid_id(canonical)
            && crate::musicbrainz::valid_id(id)
            && facts
                .edition_lookup_mbid
                .as_deref()
                .is_some_and(|alias| crate::musicbrainz::same_id(alias, id))
    }

    /// The entity this record describes.
    pub fn entity(&self) -> EntityRef {
        EntityRef {
            kind: self.facts.kind(),
            key: self.key.clone(),
        }
    }

    /// Local identifier in this claim's MusicBrainz namespace, without deciding trust.
    /// Release editions and release groups must never be compared across namespaces.
    pub fn local_musicbrainz_id<'a>(&self, catalog: &'a crate::model::Catalog) -> Option<&'a str> {
        if self.source != MUSICBRAINZ
            && !(self.source == crate::acoustid::SOURCE && matches!(self.facts, Facts::Track(_)))
        {
            return None;
        }
        local_musicbrainz_id(catalog, self)
    }

    /// The retained MusicBrainz album identifier with its original namespace.
    ///
    /// An edition fallback is identified by the same UUID in `source_id` and
    /// [`ReleaseFacts::edition_mbid`], as stored by [`crate::musicbrainz::release`].
    /// Valid UUID case variants retain that namespace.
    /// Older snapshots without an edition ID retain their established group
    /// interpretation. This classifies the stored claim; it neither establishes
    /// trust nor invents a missing group identifier.
    pub fn musicbrainz_release_identity(&self) -> Option<MusicBrainzReleaseIdentity<'_>> {
        if self.source != MUSICBRAINZ {
            return None;
        }
        let Facts::Release(facts) = &self.facts else {
            return None;
        };
        let id = self.source_id.as_deref()?;
        Some(
            if facts
                .edition_mbid
                .as_deref()
                .is_some_and(|edition| crate::musicbrainz::same_id(edition, id))
            {
                MusicBrainzReleaseIdentity::Edition(id)
            } else {
                MusicBrainzReleaseIdentity::ReleaseGroup(id)
            },
        )
    }
}

// --------------------------------------------------------------------------
// The store
// --------------------------------------------------------------------------

/// Everything other sources have said, as it sits in `sources.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sources {
    /// One row per entity and source.
    pub records: Vec<SourceRecord>,
    /// Explicit answers to claims that could not safely resolve themselves.
    pub reviews: Vec<SourceReview>,
    /// User decisions about individual source credits.
    pub credit_exclusions: Vec<CreditExclusion>,
}

/// One retained answer per edition and provider, resolving former disc folders.
#[derive(Default)]
pub struct EditionSources<'a> {
    records: BTreeMap<Id, BTreeMap<&'a str, EditionAnswer<'a>>>,
}

struct EditionAnswer<'a> {
    exact: bool,
    record: Option<&'a SourceRecord>,
}

impl<'a> EditionSources<'a> {
    fn add(&mut self, id: Id, record: &'a SourceRecord, exact: bool) {
        use std::collections::btree_map::Entry;
        match self
            .records
            .entry(id)
            .or_default()
            .entry(record.source.as_str())
        {
            Entry::Vacant(slot) => {
                slot.insert(EditionAnswer {
                    exact,
                    record: Some(record),
                });
            }
            Entry::Occupied(mut slot) if !slot.get().exact => {
                // A canonical snapshot wins. Two legacy snapshots alone cannot
                // decide which former disc's answer or review should apply.
                slot.insert(EditionAnswer {
                    exact,
                    record: exact.then_some(record),
                });
            }
            Entry::Occupied(_) => {}
        }
    }

    /// The canonical answer, or the sole eligible legacy answer for this edition.
    pub fn get(&self, edition: Id, source: &str) -> Option<&'a SourceRecord> {
        self.records.get(&edition)?.get(source)?.record
    }

    /// Selected observations with their resolved local edition.
    pub fn iter(&self) -> impl Iterator<Item = (Id, &'a SourceRecord)> + '_ {
        self.records.iter().flat_map(|(&id, answers)| {
            answers
                .values()
                .filter_map(move |answer| answer.record.map(|record| (id, record)))
        })
    }
}

pub(crate) fn display_names(record: &SourceRecord) -> Option<(&str, &[String])> {
    if record.source != ARTIST_DISPLAY {
        return None;
    }
    let Facts::Artist(facts) = &record.facts else {
        return None;
    };
    Some((facts.sort_name.as_deref()?, &facts.aliases))
}

/// Keep indexed projections and direct decisions on the same provider identity key.
pub(crate) fn source_id_key<'a>(source: &str, id: Option<&'a str>) -> Option<Cow<'a, str>> {
    id.map(|id| {
        let musicbrainz_uuid = matches!(
            source,
            MUSICBRAINZ
                | crate::acoustid::SOURCE
                | crate::fanarttv::SOURCE
                | crate::fanarttv::LOGO_SOURCE
                | crate::fanarttv::LABEL_LOGO_SOURCE
                | crate::fanarttv::ARTWORK_SOURCE
                | crate::fanarttv::PORTRAIT_ARTWORK_SOURCE
                | crate::fanarttv::BACKGROUND_SOURCE
                | crate::fanarttv::BANNER_SOURCE
                | crate::fanarttv::ALBUM_COVER_SOURCE
                | crate::fanarttv::CDART_SOURCE
        );
        if musicbrainz_uuid {
            crate::musicbrainz::id_key(id)
        } else if matches!(
            source,
            crate::coverart::SOURCE | crate::coverart::ARTWORK_SOURCE
        ) && let Some(identity) = crate::coverart::index_identity(id)
        {
            let uuid = match identity {
                MusicBrainzReleaseIdentity::Edition(uuid)
                | MusicBrainzReleaseIdentity::ReleaseGroup(uuid) => uuid,
            };
            if uuid.bytes().any(|byte| byte.is_ascii_uppercase()) {
                Cow::Owned(format!(
                    "{}{}",
                    &id[..id.len() - uuid.len()],
                    uuid.to_ascii_lowercase()
                ))
            } else {
                Cow::Borrowed(id)
            }
        } else {
            Cow::Borrowed(id)
        }
    })
}

/// Compare captured provider selectors, preserving namespace and legacy literal IDs.
pub fn same_source_id(source: &str, left: Option<&str>, right: Option<&str>) -> bool {
    left == right || source_id_key(source, left) == source_id_key(source, right)
}

impl Sources {
    /// Administrator-entered names affect display and search, without changing artist identity.
    pub fn artist_display<'a>(
        &'a self,
        reference: &EntityRef,
        artist: &'a crate::model::Artist,
    ) -> (&'a str, &'a [String]) {
        self.get(reference, ARTIST_DISPLAY)
            .and_then(display_names)
            .unwrap_or((&artist.sort_name, &artist.aliases))
    }
    /// What one source says about one entity, if it has said anything.
    pub fn get(&self, entity: &EntityRef, source: &str) -> Option<&SourceRecord> {
        self.records
            .iter()
            .find(|r| r.source == source && r.key == entity.key && r.facts.kind() == entity.kind)
    }

    /// Everything every source says about one entity.
    ///
    /// Several rows are the point rather than a defect: two sources that
    /// disagree are two rows, and the disagreement is reported instead of
    /// being resolved behind the user's back.
    pub fn about<'a>(&'a self, entity: &'a EntityRef) -> impl Iterator<Item = &'a SourceRecord> {
        self.records
            .iter()
            .filter(move |r| r.key == entity.key && r.facts.kind() == entity.kind)
    }

    /// The current decision for this exact source claim.
    pub fn review_for(&self, record: &SourceRecord) -> Option<&SourceReview> {
        self.review_for_identity(&record.entity(), &record.source, record.review_source_id())
    }

    /// A retained decision for an exact provider identity, even without a cached snapshot.
    pub fn review_for_identity(
        &self,
        entity: &EntityRef,
        source: &str,
        source_id: Option<&str>,
    ) -> Option<&SourceReview> {
        self.reviews.iter().find(|review| {
            review.entity == *entity
                && review.source == source
                && same_source_id(source, review.source_id.as_deref(), source_id)
        })
    }

    /// Whether a source record is safe to use as a graph relationship.
    ///
    /// A decision wins over the mechanical confidence. With no decision, only
    /// exact attachments that do not contradict a local MusicBrainz identity
    /// are trusted.
    pub fn is_trusted(&self, catalog: &crate::model::Catalog, record: &SourceRecord) -> bool {
        if let Some(review) = self.review_for(record) {
            return trusted_with_identity(record, None, Some(review.decision));
        }
        if self.contradicts_linked_identity(catalog, record) {
            return false;
        }
        let local_id = if record.source == MUSICBRAINZ && record.confidence.is_certain() {
            local_musicbrainz_id(catalog, record)
        } else {
            None
        };
        trusted_with_identity(record, local_id, None)
    }

    /// Whether a biography cache belongs to a different known provider identity.
    ///
    /// Only a trusted MusicBrainz relationship can establish a contradiction.
    /// Missing relationships and pending proposals do not invalidate independent
    /// evidence. This is a cache identity check, not a review decision: explicit
    /// reviews of the biography itself still take priority in `is_trusted`.
    pub fn contradicts_linked_identity(
        &self,
        catalog: &crate::model::Catalog,
        record: &SourceRecord,
    ) -> bool {
        if !matches!(
            record.source.as_str(),
            crate::wikipedia::SOURCE | crate::discogs::SOURCE
        ) {
            return false;
        }
        let Some(identity) = self.get(&record.entity(), MUSICBRAINZ) else {
            return false;
        };
        self.contradicts_linked_identity_with(catalog, record, identity)
    }

    /// Check a provider record against a MusicBrainz claim already selected for the entity.
    pub fn contradicts_linked_identity_with(
        &self,
        catalog: &crate::model::Catalog,
        record: &SourceRecord,
        identity: &SourceRecord,
    ) -> bool {
        if identity.source != MUSICBRAINZ || !self.is_trusted(catalog, identity) {
            return false;
        }
        let expected = match (record.source.as_str(), &identity.facts) {
            (crate::wikipedia::SOURCE, Facts::Artist(facts)) => facts
                .wikidata
                .as_deref()
                .and_then(crate::wikipedia::entity_id),
            (crate::wikipedia::SOURCE, Facts::Label(facts)) => facts
                .wikidata
                .as_deref()
                .and_then(crate::wikipedia::entity_id),
            (crate::discogs::SOURCE, Facts::Label(facts)) => facts
                .discogs
                .as_deref()
                .and_then(crate::discogs::label_id)
                .map(|id| id.to_string()),
            _ => None,
        };
        expected.is_some_and(|id| record.source_id.as_deref() != Some(id.as_str()))
    }

    /// Trust a track claim whose canonical recording is already resolved.
    /// Reusing that endpoint avoids searching every local path for each claim.
    pub(crate) fn is_trusted_recording(
        &self,
        catalog: &crate::model::Catalog,
        record: &SourceRecord,
        recording_id: Id,
    ) -> bool {
        if let Some(review) = self.review_for(record) {
            return trusted_with_identity(record, None, Some(review.decision));
        }
        let local_id = catalog
            .recording(recording_id)
            .and_then(|recording| recording.mbid.as_deref());
        trusted_with_identity(record, local_id, None)
    }

    /// Every current claim requiring or carrying an explicit review.
    pub fn review_items(&self, catalog: &crate::model::Catalog) -> Vec<ReviewItem> {
        let mut items = Vec::new();
        for record in &self.records {
            let review = self.review_for(record);
            let reason = match record.confidence {
                Confidence::Matched(score) => ReviewReason::Approximate { score },
                Confidence::Identified => match identity_conflict(catalog, record) {
                    Some((local_id, sourced_id)) => ReviewReason::IdentityConflict {
                        local_id,
                        sourced_id,
                    },
                    None if review.is_some() => ReviewReason::PriorDecision,
                    None => continue,
                },
            };
            items.push(ReviewItem {
                id: review_id(record),
                entity: record.entity(),
                source: record.source.clone(),
                source_id: record.review_source_id().map(str::to_owned),
                reason,
                decision: review.map(|review| review.decision),
                reviewed_at: review.map(|review| review.reviewed_at),
            });
        }
        items.sort_by(|left, right| {
            left.entity
                .kind
                .as_str()
                .cmp(right.entity.kind.as_str())
                .then_with(|| left.entity.key.cmp(&right.entity.key))
                .then_with(|| left.source.cmp(&right.source))
                .then_with(|| left.source_id.cmp(&right.source_id))
        });
        items
    }

    /// Accepts or rejects one review item selected by its full ID or an
    /// unambiguous prefix. Returns the reviewed item as it now stands.
    pub fn decide(
        &mut self,
        catalog: &crate::model::Catalog,
        selector: &str,
        decision: ReviewDecision,
        reviewed_at: u64,
    ) -> Result<ReviewItem, String> {
        let item = select_review_item(self.review_items(catalog), selector)?;
        self.set_review(SourceReview {
            entity: item.entity.clone(),
            source: item.source.clone(),
            source_id: item.source_id.clone(),
            decision,
            reviewed_at,
        });
        let mut decided = item;
        decided.decision = Some(decision);
        decided.reviewed_at = Some(reviewed_at);
        Ok(decided)
    }

    /// Removes one explicit decision. Approximate or conflicting claims return
    /// to the pending list; a claim listed solely for its decision leaves it.
    pub fn clear_review(
        &mut self,
        catalog: &crate::model::Catalog,
        selector: &str,
    ) -> Result<ReviewItem, String> {
        let item = select_review_item(self.review_items(catalog), selector)?;
        let before = self.reviews.len();
        self.reviews.retain(|review| {
            !(review.entity == item.entity
                && review.source == item.source
                && same_source_id(
                    &item.source,
                    review.source_id.as_deref(),
                    item.source_id.as_deref(),
                ))
        });
        if self.reviews.len() == before {
            return Err(format!("review {} has no decision to undo", item.id));
        }
        let mut cleared = item;
        cleared.decision = None;
        cleared.reviewed_at = None;
        Ok(cleared)
    }

    /// Stores one review, replacing the previous decision about the same
    /// exact claim.
    pub fn set_review(&mut self, review: SourceReview) -> bool {
        let same = |held: &SourceReview| {
            held.entity == review.entity
                && held.source == review.source
                && same_source_id(
                    &review.source,
                    held.source_id.as_deref(),
                    review.source_id.as_deref(),
                )
        };
        match self.reviews.iter().position(same) {
            Some(index) => {
                self.reviews[index] = review;
                true
            }
            None => {
                self.reviews.push(review);
                false
            }
        }
    }

    /// Files a record, replacing whatever that same source said before.
    ///
    /// Returns `true` when it replaced an existing row. A second fetch is an
    /// update, not a duplicate — but only for the same source: what
    /// MusicBrainz says never overwrites what a plugin said, which is the
    /// whole reason the source is part of the key.
    pub fn set(&mut self, record: SourceRecord) -> bool {
        let same = |r: &SourceRecord| {
            r.source == record.source
                && r.key == record.key
                && r.facts.kind() == record.facts.kind()
        };
        match self.records.iter().position(same) {
            Some(i) => {
                if !same_source_id(
                    &record.source,
                    self.records[i].review_source_id(),
                    record.review_source_id(),
                ) {
                    let previous = &self.records[i];
                    let old = previous.entity();
                    // Replacing this claim cannot erase independent decisions
                    // retained for a future candidate or another source identity.
                    self.reviews.retain(|review| {
                        !(review.entity == old
                            && review.source == record.source
                            && same_source_id(
                                &record.source,
                                review.source_id.as_deref(),
                                previous.review_source_id(),
                            ))
                    });
                }
                self.records[i] = record;
                true
            }
            None => {
                self.records.push(record);
                false
            }
        }
    }

    /// Source-asserted recording-to-work links that this catalog can place.
    ///
    /// The source record is keyed by a local track path, while the graph's
    /// relationship belongs to the canonical recording carrying that track.
    /// Resolving this only when read keeps rescans and source updates
    /// independent. Conflicting sources are intentionally all returned.
    pub fn work_links(&self, catalog: &crate::model::Catalog) -> Vec<SourcedWorkLink> {
        self.observed_work_links(catalog)
            .into_iter()
            .filter(SourcedWorkLink::asserts_performance)
            .collect()
    }

    /// Composition evidence with its observation host, including credits without
    /// any performance claim. Use `work_links` to navigate from a recording.
    pub fn observed_work_links(&self, catalog: &crate::model::Catalog) -> Vec<SourcedWorkLink> {
        if !self
            .records
            .iter()
            .any(|record| matches!(record.facts, Facts::Track(_)))
        {
            return Vec::new();
        }
        let recordings = recordings_by_source_key(catalog);
        self.records
            .iter()
            .filter_map(|record| {
                let Facts::Track(facts) = &record.facts else {
                    return None;
                };
                let recording_id = *recordings.get(record.key.as_str())?;
                let review = self.review_for(record).map(|review| review.decision);
                let trusted = self.is_trusted_recording(catalog, record, recording_id);
                Some(
                    facts
                        .works
                        .iter()
                        .filter(move |work| {
                            // A credit-only shell can outlast the last credit.
                            recording_work_asserted(&record.source, work)
                                || !work.credits.is_empty()
                                || !work.parents.is_empty()
                        })
                        .cloned()
                        .map(move |work| SourcedWorkLink {
                            recording_id,
                            work,
                            source: record.source.clone(),
                            confidence: record.confidence,
                            review,
                            trusted,
                            fetched_at: record.fetched_at,
                        }),
                )
            })
            .flatten()
            .collect()
    }

    /// Explicit part-of-work assertions, retaining the attachment's trust.
    pub fn work_parent_links(&self, catalog: &crate::model::Catalog) -> Vec<SourcedWorkParentLink> {
        let links = self.observed_work_links(catalog);
        if !links.iter().any(|link| !link.work.parents.is_empty()) {
            return Vec::new();
        }
        let work_recordings = recordings_by_work(
            catalog,
            links
                .iter()
                .filter(|link| link.trusted && link.asserts_performance())
                .map(|link| (link.recording_id, link.work.mbid.as_str())),
        );
        links
            .iter()
            .flat_map(|link| {
                let applicable_recording_ids = match work_recordings
                    .get(crate::musicbrainz::id_key(&link.work.mbid).as_ref())
                {
                    Some(recordings) if link.trusted => Arc::clone(recordings),
                    _ if !link.asserts_performance() => Arc::default(),
                    _ => vec![link.recording_id].into(),
                };
                link.work
                    .parents
                    .iter()
                    .cloned()
                    .map(move |parent| SourcedWorkParentLink {
                        recording_id: link.recording_id,
                        applicable_recording_ids: Arc::clone(&applicable_recording_ids),
                        child_mbid: link.work.mbid.clone(),
                        child_title: link.work.title.clone(),
                        parent,
                        source: link.source.clone(),
                        confidence: link.confidence,
                        review: link.review,
                        trusted: link.trusted,
                        fetched_at: link.fetched_at,
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    /// Rich recording and work credits that can be placed on this catalog.
    ///
    /// The relationship remains external evidence. Mapping the source record's
    /// track to its canonical recording makes it traversable without copying
    /// the claim into the tag-built catalog.
    pub fn credit_links(&self, catalog: &crate::model::Catalog) -> Vec<SourcedCreditLink> {
        let mut links = Vec::new();
        if !self
            .records
            .iter()
            .any(|record| matches!(record.facts, Facts::Track(_)))
        {
            return links;
        }
        let recordings = recordings_by_source_key(catalog);
        let mut sourced_works = Vec::new();
        for record in &self.records {
            let Facts::Track(facts) = &record.facts else {
                continue;
            };
            let Some(&recording_id) = recordings.get(record.key.as_str()) else {
                continue;
            };
            let review = self.review_for(record).map(|review| review.decision);
            let trusted = self.is_trusted_recording(catalog, record, recording_id);
            // A known manual performance must not follow its observation
            // file onto a different recording. Legacy local-only snapshots
            // still attach by path, and composition claims stay independent.
            let direct_scope_matches = record.source != "manual"
                || facts.recording.as_deref().is_none_or(|held| {
                    catalog
                        .recording(recording_id)
                        .and_then(|recording| recording.mbid.as_deref())
                        .is_some_and(|current| crate::musicbrainz::same_id(current, held))
                });
            for credit in facts.credits.iter().filter(|_| direct_scope_matches) {
                links.push(SourcedCreditLink {
                    recording_id,
                    applicable_recording_ids: vec![recording_id].into(),
                    work: None,
                    credit: credit.clone(),
                    source: record.source.clone(),
                    confidence: record.confidence,
                    review,
                    trusted,
                    excluded: false,
                    fetched_at: record.fetched_at,
                });
            }
            for work in &facts.works {
                if trusted && !work.mbid.is_empty() && recording_work_asserted(&record.source, work)
                {
                    sourced_works.push((recording_id, work.mbid.as_str()));
                }
                for credit in &work.credits {
                    links.push(SourcedCreditLink {
                        recording_id,
                        applicable_recording_ids: if recording_work_asserted(&record.source, work) {
                            vec![recording_id].into()
                        } else {
                            Arc::default()
                        },
                        work: Some(work.clone()),
                        credit: credit.clone(),
                        source: record.source.clone(),
                        confidence: record.confidence,
                        review,
                        trusted,
                        excluded: false,
                        fetched_at: record.fetched_at,
                    });
                }
            }
        }
        let work_recordings = recordings_by_work(catalog, sourced_works);
        for link in &mut links {
            if !self.credit_exclusions.is_empty() {
                link.excluded =
                    crate::graph::credit_reference(catalog, link).is_some_and(|reference| {
                        self.credit_exclusions.iter().any(|decision| {
                            crate::graph::same_credit_relation(
                                catalog,
                                &decision.relation,
                                &reference,
                            )
                        })
                    });
                link.trusted &= !link.excluded;
            }
            if link.trusted
                && let Some(work) = &link.work
            {
                match work_recordings.get(crate::musicbrainz::id_key(&work.mbid).as_ref()) {
                    Some(recordings) => link.applicable_recording_ids = Arc::clone(recordings),
                    None if !recording_work_asserted(&link.source, work) => {
                        link.applicable_recording_ids = Arc::default();
                    }
                    None => {}
                }
            }
        }
        links
    }

    /// Index the retained edition answers for batch operations.
    pub fn edition_sources(&self, catalog: &crate::model::Catalog) -> EditionSources<'_> {
        let mut selected = EditionSources::default();
        let mut records = self
            .records
            .iter()
            .filter(|record| matches!(&record.facts, Facts::Release(_)))
            .peekable();
        if records.peek().is_none() {
            return selected;
        }
        let references =
            crate::user::ReferenceIndex::new(catalog, BTreeSet::from([EntityKind::Release]));
        for record in records {
            let Some(id) = references.resolve(&record.entity()) else {
                continue;
            };
            let exact = EntityRef::of(catalog, EntityKind::Release, id)
                .is_some_and(|current| current.key == record.key);
            selected.add(id, record, exact);
        }
        selected
    }

    /// The same selection for one edition, without indexing unrelated albums.
    pub fn edition_sources_for(
        &self,
        catalog: &crate::model::Catalog,
        id: Id,
    ) -> EditionSources<'_> {
        let mut selected = EditionSources::default();
        let Some(current) = EntityRef::of(catalog, EntityKind::Release, id) else {
            return selected;
        };
        for record in self
            .records
            .iter()
            .filter(|record| matches!(&record.facts, Facts::Release(_)))
        {
            let exact = record.key == current.key;
            if exact
                || (crate::user::legacy_release_parent_key(&record.key).as_deref()
                    == Some(current.key.as_str())
                    && record.entity().resolve(catalog) == Some(id))
            {
                selected.add(id, record, exact);
            }
        }
        selected
    }

    /// Credits anchored to an exact fetched edition or an explicit local
    /// manual correction. A release-group-only answer cannot supply these.
    pub fn edition_credit_links(
        &self,
        catalog: &crate::model::Catalog,
    ) -> Vec<SourcedEditionCreditLink> {
        self.project_edition_credits(catalog, self.edition_sources(catalog).iter())
    }

    /// Project the selected edition's canonical or unambiguous legacy evidence.
    pub fn edition_credit_links_for(
        &self,
        catalog: &crate::model::Catalog,
        edition: &EntityRef,
    ) -> Vec<SourcedEditionCreditLink> {
        let Some(id) = edition
            .resolve(catalog)
            .filter(|_| edition.kind == EntityKind::Release)
        else {
            return Vec::new();
        };
        self.project_edition_credits(catalog, self.edition_sources_for(catalog, id).iter())
    }

    fn project_edition_credits<'a>(
        &self,
        catalog: &crate::model::Catalog,
        records: impl Iterator<Item = (Id, &'a SourceRecord)>,
    ) -> Vec<SourcedEditionCreditLink> {
        let mut links = Vec::new();
        for (release_id, record) in records {
            let Facts::Release(facts) = &record.facts else {
                continue;
            };
            let Some(release) = catalog.release(release_id) else {
                continue;
            };
            let local_manual = record.source == "manual" && facts.edition_mbid.is_none();
            let identified_edition = release
                .mbid
                .as_deref()
                .is_some_and(|id| record.matches_edition(id));
            // The user's explicit local scope is independent of whether its
            // tags carry an MBID. A fetched missing ID proves no edition.
            if !local_manual && !identified_edition {
                continue;
            }
            let review = self.review_for(record).map(|review| review.decision);
            let local = record
                .musicbrainz_release_identity()
                .and_then(|identity| identity.local_id(catalog, release));
            let trusted = trusted_with_identity(record, local, review);
            for credit in &facts.credits {
                links.push(SourcedEditionCreditLink {
                    release_id,
                    credit: credit.clone(),
                    source: record.source.clone(),
                    confidence: record.confidence,
                    review,
                    trusted,
                    excluded: false,
                    fetched_at: record.fetched_at,
                });
            }
        }
        if self.credit_exclusions.is_empty() {
            return links;
        }
        for link in &mut links {
            link.excluded =
                crate::graph::edition_credit_reference(catalog, link).is_some_and(|reference| {
                    self.credit_exclusions.iter().any(|decision| {
                        crate::graph::same_credit_relation(catalog, &decision.relation, &reference)
                    })
                });
            link.trusted &= !link.excluded;
        }
        links
    }

    /// Exclude one relationship without losing the underlying fetched claim.
    pub fn exclude_credit(&mut self, relation: RelationRef, at: u64) {
        if let Some(existing) = self
            .credit_exclusions
            .iter_mut()
            .find(|row| row.relation == relation)
        {
            existing.excluded_at = at;
        } else {
            self.credit_exclusions.push(CreditExclusion {
                relation,
                excluded_at: at,
            });
        }
    }

    /// Exclude a current credit while retaining its artist's exact identity.
    /// Keeping a known MBID makes the decision survive the artist entering or
    /// leaving local tags without changing displayed relationship selectors.
    pub fn exclude_credit_in(
        &mut self,
        catalog: &crate::model::Catalog,
        relation: RelationRef,
        at: u64,
    ) {
        self.exclude_credit(
            crate::graph::canonical_credit_relation(catalog, relation),
            at,
        );
    }

    /// Take back one exclusion and make the original claim eligible again.
    pub fn restore_credit(&mut self, relation: &RelationRef) -> bool {
        let before = self.credit_exclusions.len();
        self.credit_exclusions
            .retain(|row| &row.relation != relation);
        self.credit_exclusions.len() < before
    }

    /// Restore a credit selected from the current catalog, including an older
    /// exclusion whose named endpoint now has an exact MusicBrainz identity.
    pub fn restore_credit_in(
        &mut self,
        catalog: &crate::model::Catalog,
        relation: &RelationRef,
    ) -> bool {
        let before = self.credit_exclusions.len();
        self.credit_exclusions
            .retain(|row| !crate::graph::same_credit_relation(catalog, &row.relation, relation));
        self.credit_exclusions.len() < before
    }

    /// Dated group memberships, retaining external endpoints when the related
    /// artist is not part of the local catalog.
    pub fn membership_links(&self, catalog: &crate::model::Catalog) -> Vec<SourcedMembershipLink> {
        let mut links = Vec::new();
        let mut artist_identities = None;
        for record in &self.records {
            let Facts::Artist(facts) = &record.facts else {
                continue;
            };
            let Some(artist) = record
                .entity()
                .resolve(catalog)
                .and_then(|id| catalog.artist(id))
            else {
                continue;
            };
            let inherited_rejection = crate::places::current_artist_rejection(self, artist, record);
            let review = inherited_rejection
                .or_else(|| self.review_for(record))
                .map(|review| review.decision);
            let trusted = inherited_rejection.is_none() && self.is_trusted(catalog, record);
            for membership in &facts.members {
                let related_artist_id = artist_identities
                    .get_or_insert_with(|| crate::credit_artists::CreditArtists::new(catalog, self))
                    .member(&membership.mbid);
                links.push(SourcedMembershipLink {
                    artist_id: artist.id,
                    related_artist_id,
                    membership: membership.clone(),
                    source: record.source.clone(),
                    confidence: record.confidence,
                    review,
                    trusted,
                    fetched_at: record.fetched_at,
                });
            }
        }
        links
    }

    /// Certain source-backed works matching a title or MusicBrainz ID.
    ///
    /// Approximate attachment records stay visible through [`Sources::work_links`]
    /// but do not become navigation targets. This is the boundary between
    /// evidence and a relationship safe enough to traverse. Once a title matches,
    /// the work includes all trusted recording links for its identifier.
    pub fn find_sourced_works(
        &self,
        catalog: &crate::model::Catalog,
        query: &str,
    ) -> Vec<SourcedWork> {
        let key = crate::text::normalize(query);
        let links = self.observed_work_links(catalog);
        let mut grouped: BTreeMap<String, SourcedWork> = BTreeMap::new();
        for link in links.iter().filter(|link| link.trusted).filter(|link| {
            let title_matches = if key.is_empty() {
                !query.trim().is_empty() && link.work.title.trim() == query.trim()
            } else {
                crate::text::normalize(&link.work.title).contains(&key)
            };
            crate::musicbrainz::same_id(&link.work.mbid, query) || title_matches
        }) {
            let entry = grouped
                .entry(crate::musicbrainz::id_key(&link.work.mbid).into_owned())
                .or_insert_with(|| SourcedWork {
                    mbid: link.work.mbid.clone(),
                    title: link.work.title.clone(),
                    links: Vec::new(),
                });
            if entry.title.is_empty() && !link.work.title.is_empty() {
                entry.title = link.work.title.clone();
            }
        }
        let exact = crate::musicbrainz::id_key(query);
        if grouped.contains_key(exact.as_ref()) {
            grouped.retain(|id, _| id.as_str() == exact.as_ref());
        }
        // The title selects the work identity. A different title on another
        // recording of that work still belongs to the selected identity.
        for link in links
            .into_iter()
            .filter(|link| link.trusted && link.asserts_performance())
        {
            let id = crate::musicbrainz::id_key(&link.work.mbid);
            if let Some(entry) = grouped.get_mut(id.as_ref())
                && !entry.links.contains(&link)
            {
                entry.links.push(link);
            }
        }
        grouped.into_values().collect()
    }

    /// Reconciles one label's explicit tag identity with its source record.
    pub fn label_identity(
        &self,
        catalog: &crate::model::Catalog,
        label_id: Id,
    ) -> Option<LabelIdentityResolution> {
        let label = catalog.label(label_id)?;
        let entity = EntityRef::of(catalog, EntityKind::Label, label_id)?;
        let source = self.get(&entity, MUSICBRAINZ);
        let local = label
            .mbid
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty());
        let Some(record) = source else {
            return local.map(|mbid| LabelIdentityResolution::Local {
                mbid: mbid.to_string(),
            });
        };
        let sourced = record
            .source_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty());
        let Some(sourced) = sourced else {
            return local.map(|mbid| LabelIdentityResolution::Local {
                mbid: mbid.to_string(),
            });
        };

        if let Some(review) = self.review_for(record) {
            return Some(match review.decision {
                ReviewDecision::Accepted => LabelIdentityResolution::Accepted {
                    mbid: sourced.to_string(),
                    local_mbid: local.map(str::to_string),
                    source: record.source.clone(),
                    fetched_at: record.fetched_at,
                    reviewed_at: review.reviewed_at,
                },
                ReviewDecision::Rejected => LabelIdentityResolution::Rejected {
                    local_mbid: local.map(str::to_string),
                    sourced_mbid: sourced.to_string(),
                    source: record.source.clone(),
                    reviewed_at: review.reviewed_at,
                },
            });
        }

        if !record.confidence.is_certain() {
            return Some(LabelIdentityResolution::Suggested {
                mbid: sourced.to_string(),
                source: record.source.clone(),
                confidence: record.confidence,
                fetched_at: record.fetched_at,
            });
        }
        match local {
            None => Some(LabelIdentityResolution::Confirmed {
                mbid: sourced.to_string(),
                source: record.source.clone(),
                fetched_at: record.fetched_at,
            }),
            Some(local)
                if crate::musicbrainz::same_id(local, sourced)
                    || record
                        .musicbrainz_lookup_alias()
                        .is_some_and(|alias| crate::musicbrainz::same_id(alias, local)) =>
            {
                Some(LabelIdentityResolution::Agrees {
                    mbid: sourced.to_string(),
                    source: record.source.clone(),
                    fetched_at: record.fetched_at,
                })
            }
            Some(local) => Some(LabelIdentityResolution::Conflict {
                local_mbid: local.to_string(),
                sourced_mbid: sourced.to_string(),
                source: record.source.clone(),
                fetched_at: record.fetched_at,
            }),
        }
    }

    /// MusicBrainz label identities that this catalog can place.
    ///
    /// Searches are deliberately absent: an equally named label is not an
    /// identity. The `Identified` confidence records are identifier lookups.
    pub fn label_identities(&self, catalog: &crate::model::Catalog) -> Vec<SourcedLabelIdentity> {
        catalog
            .labels
            .iter()
            .filter_map(|label| match self.label_identity(catalog, label.id)? {
                LabelIdentityResolution::Confirmed {
                    mbid, fetched_at, ..
                }
                | LabelIdentityResolution::Agrees {
                    mbid, fetched_at, ..
                }
                | LabelIdentityResolution::Accepted {
                    mbid, fetched_at, ..
                } => Some(SourcedLabelIdentity {
                    label_id: label.id,
                    mbid,
                    fetched_at,
                }),
                LabelIdentityResolution::Local { .. }
                | LabelIdentityResolution::Suggested { .. }
                | LabelIdentityResolution::Conflict { .. }
                | LabelIdentityResolution::Rejected { .. } => None,
            })
            .collect()
    }

    /// Drops everything one source ever said, and reports how much that was.
    ///
    /// The counterpart of an attributed layer: a value that can be traced to a
    /// source can also be removed by naming that source, without touching what
    /// anybody else said.
    pub fn forget(&mut self, source: &str) -> usize {
        let before = self.records.len();
        self.records.retain(|r| r.source != source);
        self.reviews.retain(|review| review.source != source);
        self.credit_exclusions
            .retain(|decision| decision.relation.provenance != source);
        before - self.records.len()
    }

    /// Drops everything said about one entity, whoever said it.
    pub fn forget_entity(&mut self, entity: &EntityRef) -> usize {
        let before = self.records.len();
        self.records
            .retain(|r| !(r.key == entity.key && r.facts.kind() == entity.kind));
        self.reviews.retain(|review| review.entity != *entity);
        before - self.records.len()
    }
}

fn local_musicbrainz_id<'a>(
    catalog: &'a crate::model::Catalog,
    record: &SourceRecord,
) -> Option<&'a str> {
    let entity = record.entity();
    let id = entity.resolve(catalog)?;
    match entity.kind {
        EntityKind::Artist => catalog.artist(id)?.mbid.as_deref(),
        EntityKind::Release => record
            .musicbrainz_release_identity()?
            .local_id(catalog, catalog.release(id)?),
        EntityKind::Track => catalog
            .track(id)
            .and_then(|track| catalog.recording(track.recording_id))
            .and_then(|recording| recording.mbid.as_deref()),
        EntityKind::Label => catalog.label(id)?.mbid.as_deref(),
        _ => None,
    }
}

fn recordings_by_source_key(catalog: &crate::model::Catalog) -> BTreeMap<String, Id> {
    catalog
        .tracks
        .iter()
        .filter_map(|track| {
            Some((
                track.source_key(&catalog.file(track.file_id)?.path),
                track.recording_id,
            ))
        })
        .collect()
}

fn recording_work_asserted(source: &str, work: &WorkLink) -> bool {
    source != "manual" || !work.credit_only
}

/// Resolve one readable title per selected work identity.
///
/// A unique local title wins, then trusted direct evidence, then a title from
/// a trusted parent relationship. A duplicated local ID cannot choose a title.
pub fn work_titles<'a>(
    catalog: &'a Catalog,
    links: &'a [SourcedWorkLink],
    accepts: impl Fn(&str) -> bool,
) -> BTreeMap<Cow<'a, str>, &'a str> {
    use crate::musicbrainz::id_key;

    let mut sourced = BTreeMap::new();
    for link in links.iter().filter(|link| link.trusted) {
        let direct = std::iter::once((false, &link.work.mbid, &link.work.title));
        let parents = link
            .work
            .parents
            .iter()
            .map(|parent| (true, &parent.mbid, &parent.title));
        for (is_parent, mbid, title) in direct.chain(parents) {
            if title.trim().is_empty() {
                continue;
            }
            let key = id_key(mbid);
            if !accepts(key.as_ref()) {
                continue;
            }
            let candidate = (is_parent, Reverse(link.fetched_at), title.as_str());
            let best = sourced.entry(key).or_insert(candidate);
            *best = (*best).min(candidate);
        }
    }
    let mut titles: BTreeMap<_, _> = sourced
        .into_iter()
        .map(|(id, (_, _, title))| (id, title))
        .collect();
    let mut local = BTreeMap::<Cow<'a, str>, Option<&'a str>>::new();
    for work in &catalog.works {
        let key = id_key(&work.mbid);
        if !accepts(key.as_ref()) {
            continue;
        }
        local
            .entry(key)
            .and_modify(|title| *title = None)
            .or_insert(Some(work.title.as_str()));
    }
    titles.extend(local.into_iter().filter_map(|(id, title)| {
        title
            .filter(|title| !title.trim().is_empty())
            .map(|title| (id, title))
    }));
    titles
}

fn recordings_by_work<'a>(
    catalog: &'a crate::model::Catalog,
    sourced: impl IntoIterator<Item = (Id, &'a str)>,
) -> BTreeMap<Cow<'a, str>, Arc<[Id]>> {
    let mut recordings: BTreeMap<Cow<'a, str>, BTreeSet<Id>> = BTreeMap::new();
    for work in catalog.works.iter().filter(|work| !work.mbid.is_empty()) {
        recordings
            .entry(crate::musicbrainz::id_key(&work.mbid))
            .or_default()
            .extend(work.recording_ids.iter().copied());
    }
    for (recording_id, mbid) in sourced {
        if !mbid.is_empty() {
            recordings
                .entry(crate::musicbrainz::id_key(mbid))
                .or_default()
                .insert(recording_id);
        }
    }
    recordings
        .into_iter()
        .map(|(mbid, ids)| (mbid, ids.into_iter().collect::<Vec<_>>().into()))
        .collect()
}

fn identity_conflict(
    catalog: &crate::model::Catalog,
    record: &SourceRecord,
) -> Option<(String, String)> {
    if record.source != MUSICBRAINZ {
        return None;
    }
    let local = local_musicbrainz_id(catalog, record);
    identity_conflict_with_id(record, local)
}

fn identity_conflict_with_id(
    record: &SourceRecord,
    local_id: Option<&str>,
) -> Option<(String, String)> {
    if record.source != MUSICBRAINZ {
        return None;
    }
    let sourced = record
        .source_id
        .as_deref()
        .or_else(|| record.musicbrainz_recording_identity())?
        .trim();
    if sourced.is_empty() {
        return None;
    }
    let local = local_id?.trim();
    let verified_alias = record
        .musicbrainz_lookup_alias()
        .is_some_and(|alias| crate::musicbrainz::same_id(alias, local));
    (!crate::musicbrainz::same_id(local, sourced) && !verified_alias)
        .then(|| (local.to_string(), sourced.to_string()))
}

/// Apply the ordinary trust rule after a caller has resolved the identity
/// and indexed its exact review, without rescanning either table per claim.
pub(crate) fn trusted_with_identity(
    record: &SourceRecord,
    local_musicbrainz_id: Option<&str>,
    review: Option<ReviewDecision>,
) -> bool {
    // Contradictory canonical fields establish no recording scope, including
    // for a reviewed claim. Legacy snapshots with one selector stay readable.
    if record.source == MUSICBRAINZ
        && record.source_id.is_some()
        && matches!(&record.facts, Facts::Track(facts) if facts.recording.is_some())
        && record.musicbrainz_recording_identity().is_none()
    {
        return false;
    }
    if let Some(decision) = review {
        return decision == ReviewDecision::Accepted;
    }
    record.confidence.is_certain()
        && identity_conflict_with_id(record, local_musicbrainz_id).is_none()
}

fn review_id(record: &SourceRecord) -> String {
    // FNV-1a is used only as a stable compact selector, never as identity or
    // security. The command still rejects an ambiguous prefix.
    let mut hash = 0xcbf29ce484222325u64;
    let identity = source_id_key(&record.source, record.review_source_id());
    for part in [
        record.facts.kind().as_str(),
        record.key.as_str(),
        record.source.as_str(),
        identity.as_deref().unwrap_or(""),
    ] {
        for byte in part.as_bytes().iter().copied().chain(std::iter::once(0)) {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x100000001b3);
        }
    }
    format!("{hash:016x}")
}

fn select_review_item(items: Vec<ReviewItem>, selector: &str) -> Result<ReviewItem, String> {
    let selector = selector.trim().to_ascii_lowercase();
    if selector.is_empty() {
        return Err("a review ID is required; run aede review to list them".to_string());
    }
    let mut matched = items
        .into_iter()
        .filter(|item| item.id.starts_with(&selector));
    let Some(item) = matched.next() else {
        return Err(format!(
            "no review starts with \"{selector}\"; run aede review --all for the current list"
        ));
    };
    if matched.next().is_some() {
        return Err(format!(
            "review ID \"{selector}\" is ambiguous; copy more characters from aede review --all"
        ));
    }
    Ok(item)
}

// --------------------------------------------------------------------------
// How much of it the catalog can currently place
// --------------------------------------------------------------------------

/// How many records the catalog can place, and how many are waiting.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Attachment {
    /// Records whose entity is in the catalog.
    pub attached: usize,
    /// Records whose entity is not, and which are kept exactly as they are.
    pub waiting: usize,
}

/// Counts what this catalog can currently place.
///
/// Nothing is rewritten here, and that is the difference with
/// [`crate::user::reconcile`]. Annotations are reattached in place because a
/// note whose file moved is **lost** otherwise, so it is worth guessing from a
/// name and a size when exactly one file matches.
///
/// A fetched value is not in that position: it is re-fetchable. A release key
/// carries the folder the album sits in, so moving an album does break the
/// attachment — and the right answer there is to ask the source again, not to
/// guess. Guessing would risk filing what MusicBrainz said about one album
/// onto another to save a network call, which is a poor trade in a layer whose
/// whole promise is that every value can be traced to what it describes.
///
/// So a record that does not resolve simply waits, exactly as an imported
/// analysis waits for the file it describes to be scanned.
pub fn attachment(sources: &Sources, catalog: &crate::model::Catalog) -> Attachment {
    let mut report = Attachment::default();
    for record in &sources.records {
        match record.entity().resolve(catalog).is_some() {
            true => report.attached += 1,
            false => report.waiting += 1,
        }
    }
    report
}

// --------------------------------------------------------------------------
// The verdict, which is derived and never stored
// --------------------------------------------------------------------------

/// What a source's value amounts to, next to the tag it can be compared with.
///
/// **Derived on read, never stored.** A stored "agrees" goes stale the moment
/// the file is re-tagged, and the catalog would then hold a claim it has
/// stopped being able to justify. What is stored is the answer itself, whole;
/// this is computed from it. That is also what makes "does my tag still
/// match?" an offline question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// The source and the tag say the same thing.
    Agrees,
    /// They do not, and both are named so the reader can judge.
    Differs {
        /// What the source says.
        theirs: String,
        /// What the tag says.
        yours: String,
    },
    /// One side has no usable value to compare.
    NothingToCompare,
}

/// Compares what a source says with what the tags say.
///
/// The comparison goes through [`crate::text::normalize`], the same
/// normalisation the catalog uses to decide that two spellings are one name.
/// Names made entirely of punctuation or symbols compare literally. `Album` and `album`,
/// `Björk` and `Bjork`, `The Beatles` and `Beatles, The` are agreement, and
/// reporting them as disagreement would train the reader to skip the report.
///
/// What it does **not** fold is worth stating, because it is the case that
/// will produce the first false alarm: `&` and `and` are different words to
/// `normalize`, so `Rock & Roll` against `Rock and Roll` is reported as a
/// difference. Widening the normalisation is the wrong fix — it is the
/// catalog's identity function, and loosening it there to quiet a report here
/// would start merging artists. If the noise becomes real, the answer is a
/// comparison of its own, not a change to what counts as one name.
pub fn verdict(theirs: &str, yours: Option<&str>) -> Verdict {
    let Some(name) = crate::text::SearchText::new(theirs) else {
        return Verdict::NothingToCompare;
    };
    let Some(yours) = yours.map(str::trim).filter(|y| !y.is_empty()) else {
        return Verdict::NothingToCompare;
    };
    match name.name_key(yours).as_ref() == name.needle() {
        true => Verdict::Agrees,
        false => Verdict::Differs {
            theirs: theirs.trim().to_string(),
            yours: yours.to_string(),
        },
    }
}

/// Compares an external release type with the edition's track tags and returns
/// the physical path supplying the local value when they disagree.
pub fn verdict_release_type<'a>(
    catalog: &'a Catalog,
    release: &'a Release,
    theirs: &str,
) -> (Verdict, Option<&'a str>) {
    let Some(name) = crate::text::SearchText::new(theirs) else {
        return (Verdict::NothingToCompare, None);
    };
    let mut tags = crate::release_types::local_type_tags(catalog, release);
    let Some((first, path)) = tags.next() else {
        return (Verdict::NothingToCompare, None);
    };
    let agrees = |tag| {
        crate::release_types::type_tokens(tag)
            .any(|token| name.name_key(token).as_ref() == name.needle())
    };
    if agrees(first) || tags.any(|(tag, _)| agrees(tag)) {
        return (Verdict::Agrees, None);
    }
    let verdict = verdict(theirs, Some(first));
    let path = matches!(verdict, Verdict::Differs { .. }).then_some(path);
    (verdict, path)
}

/// One external label can agree with any complete label name on the edition.
pub fn verdict_release_label(catalog: &Catalog, release: &Release, theirs: &str) -> Verdict {
    let Some(name) = crate::text::SearchText::new(theirs) else {
        return Verdict::NothingToCompare;
    };
    let labels: Vec<_> = release
        .label_ids
        .iter()
        .filter_map(|&id| catalog.label(id))
        .map(|label| label.name.trim())
        .filter(|name| !name.is_empty())
        .collect();
    if labels.is_empty() {
        return Verdict::NothingToCompare;
    }
    if labels
        .iter()
        .any(|label| name.name_key(label).as_ref() == name.needle())
    {
        Verdict::Agrees
    } else {
        Verdict::Differs {
            theirs: theirs.trim().into(),
            yours: labels.join(", "),
        }
    }
}

/// The verdict for a field that holds a **set**, not a value: genres.
///
/// Comparing sets as strings is what produced the first false alarm of this
/// layer: MusicBrainz said `pop, dance-pop, electropop, europop`, the files said
/// `Rock, Pop`, and the report called that a disagreement. It is not. The tags
/// say the record is pop *and* rock; MusicBrainz says pop and three finer words
/// for it. Nobody is contradicting anybody.
///
/// So the rule is **overlap, not equality**. Genres are not exclusive and the
/// two sides are not even trying to answer with the same granularity — one is
/// what a crowd voted, the other is what one person typed. A shared name is
/// agreement; only two sets with nothing at all in common are a difference
/// worth showing.
///
/// Splitting is done here rather than by the caller because a genre tag is
/// written in every shape: several tag values, or one value holding
/// `Rock, Pop`, `Rock; Pop` or `Rock / Pop`. All of them mean a list.
pub fn verdict_set(theirs: &[String], yours: &[String]) -> Verdict {
    compare_name_sets(theirs, yours, |values| {
        values
            .iter()
            .flat_map(|value| value.split([',', ';', '/']))
            .filter_map(crate::text::SearchText::new)
            .map(crate::text::SearchText::into_key)
            .collect()
    })
}

/// Each credited artist is already a separate name. Punctuation belongs to it.
pub(crate) fn verdict_artist_credits(theirs: &[String], yours: &[String]) -> Verdict {
    compare_name_sets(theirs, yours, |values| {
        values
            .iter()
            .filter_map(|value| crate::text::SearchText::new(value))
            .map(crate::text::SearchText::into_key)
            .collect()
    })
}

fn compare_name_sets(
    theirs: &[String],
    yours: &[String],
    keys: impl Fn(&[String]) -> Vec<String>,
) -> Verdict {
    let (source_names, local_names) = (keys(theirs), keys(yours));
    if source_names.is_empty() || local_names.is_empty() {
        return Verdict::NothingToCompare;
    }
    if source_names.iter().any(|name| local_names.contains(name)) {
        return Verdict::Agrees;
    }
    Verdict::Differs {
        theirs: theirs.join(", "),
        yours: yours.join(", "),
    }
}

/// Compares two dates written at different precisions.
///
/// The plain [`verdict`] is wrong for dates and would be wrong on nearly every
/// album: MusicBrainz answers `1973-03-01` where a tag almost always holds
/// `1973`, and reporting that as a disagreement would fill the report with
/// noise on the first run and teach the reader to stop looking.
///
/// A bare year compares at year precision. An ISO year and month also agrees
/// with a full date in that month. Two full dates still compare day by day.
/// Compact year-month and year-month-day tags use the same precision.
pub fn verdict_date(theirs: &str, yours: Option<&str>) -> Verdict {
    let Some(yours) = yours.map(str::trim).filter(|y| !y.is_empty()) else {
        return Verdict::NothingToCompare;
    };
    let theirs = theirs.trim();

    fn year(text: &str) -> Option<&str> {
        let head = text.get(..4)?;
        head.chars().all(|c| c.is_ascii_digit()).then_some(head)
    }
    fn valid_part(value: &str, max: u8) -> bool {
        value.len() == 2
            && value.bytes().all(|byte| byte.is_ascii_digit())
            && value
                .parse::<u8>()
                .is_ok_and(|value| (1..=max).contains(&value))
    }
    fn expanded(date: &str) -> Cow<'_, str> {
        if !matches!(date.len(), 6 | 8) || !date.bytes().all(|byte| byte.is_ascii_digit()) {
            return Cow::Borrowed(date);
        }
        let (year, rest) = date.split_at(4);
        let (month, day) = rest.split_at(2);
        if !valid_part(month, 12) {
            return Cow::Borrowed(date);
        }
        if day.is_empty() {
            Cow::Owned(format!("{year}-{month}"))
        } else if valid_part(day, 31) {
            Cow::Owned(format!("{year}-{month}-{day}"))
        } else {
            Cow::Borrowed(date)
        }
    }
    fn same_month(month: &str, date: &str) -> bool {
        let Some(number) = month.get(4..).and_then(|part| part.strip_prefix('-')) else {
            return false;
        };
        let Some(day) = date
            .strip_prefix(month)
            .and_then(|part| part.strip_prefix('-'))
        else {
            return false;
        };
        valid_part(number, 12) && valid_part(day, 31)
    }
    let (left, right) = (expanded(theirs), expanded(yours));
    let (Some(mine), Some(other)) = (year(&left), year(&right)) else {
        return verdict(theirs, Some(yours));
    };

    // One side is a bare year: that is the precision of the comparison, not a
    // difference of opinion about the date.
    let bare = left.len() == 4 || right.len() == 4;
    let same = match bare {
        true => mine == other,
        false => {
            same_month(&left, &right)
                || same_month(&right, &left)
                || crate::text::normalize(&left) == crate::text::normalize(&right)
        }
    };
    match same {
        true => Verdict::Agrees,
        false => Verdict::Differs {
            theirs: theirs.to_string(),
            yours: yours.to_string(),
        },
    }
}

// --------------------------------------------------------------------------
// Persistence
// --------------------------------------------------------------------------

/// Where `sources.json` sits inside a data folder.
pub fn sources_path(data_dir: &Path) -> std::path::PathBuf {
    data_dir.join(SOURCES_FILE)
}

/// Writes the layer, atomically and pretty.
///
/// Pretty like `user.json` and unlike the catalog: this file is small, and it
/// is one a user may want to open to see what was fetched and from where.
pub fn save(sources: &Sources, path: &Path) -> Result<(), crate::store::StoreError> {
    stage(sources, path)?
        .publish()
        .map_err(std::io::Error::other)?;
    Ok(())
}

pub(crate) fn stage(
    sources: &Sources,
    path: &Path,
) -> Result<crate::copy::TemporaryOutput, crate::store::StoreError> {
    Ok(crate::atomic_file::stage(
        path,
        to_json(sources).to_string_pretty().as_bytes(),
    )?)
}

/// Reads the layer; `Ok(None)` when nothing has ever been fetched.
pub fn load(path: &Path) -> Result<Option<Sources>, crate::store::StoreError> {
    let Some(mut sources) = load_all(path)? else {
        return Ok(None);
    };
    let now = crate::clock::now_seconds();
    // Display and graph exports use only current Discogs profiles. Writers
    // and source backups retain the local copy until it can be refreshed.
    sources
        .records
        .retain(|record| !record.discogs_profile_needs_refresh(now));
    Ok(Some(sources))
}

/// Read every stored claim, including Discogs profiles awaiting revalidation.
/// Only use this for a read/modify/write operation or a backup, not display.
pub fn load_all(path: &Path) -> Result<Option<Sources>, crate::store::StoreError> {
    let text = match crate::store::read_text(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let value = crate::json::parse_unique_keys(&text).map_err(crate::store::StoreError::Parse)?;
    from_json(&value).map(Some)
}

/// A list of strings, as the document carries them.
fn strings(values: &[String]) -> Json {
    Json::Arr(values.iter().map(|v| Json::Str(v.clone())).collect())
}

/// Reads back what [`strings`] wrote; an absent field is an empty list, which
/// is what an older document carries for a field this build added.
fn read_strings(value: &Json, key: &str) -> Vec<String> {
    value
        .get(key)
        .and_then(Json::as_arr)
        .map(|a| a.iter().filter_map(Json::as_string).collect())
        .unwrap_or_default()
}

fn opt_str(value: &Option<String>) -> Json {
    match value {
        Some(s) => Json::Str(s.clone()),
        None => Json::Null,
    }
}

// Retaining a readable subset would make an incomplete list look like a
// completed legacy browse, whose nonempty list is reused without a timestamp.
fn readable_discography_rows(facts: &Json) -> Option<&[Json]> {
    let rows = facts.get("discography")?.as_arr()?;
    let mut groups = BTreeSet::new();
    rows.iter()
        .all(|row| {
            row.get("mbid").and_then(Json::as_str).is_some_and(|id| {
                !id.trim().is_empty() && groups.insert(crate::musicbrainz::id_key(id))
            }) && KnownRelease::readable_types(row.get("primary_type"), row.get("secondary_types"))
                && crate::store::stored_fields(
                    row,
                    &["title", "first_released"],
                    |value| value.as_str().is_some(),
                    "invalid stored discography text",
                )
                .is_ok()
        })
        .then_some(rows)
}

fn credit_attribute_to_json(attribute: &CreditAttribute) -> Json {
    let mut row = Json::obj();
    row.set("id", opt_str(&attribute.id));
    row.set("name", attribute.name.clone().into());
    row.set("value", opt_str(&attribute.value));
    row.set("credited_as", opt_str(&attribute.credited_as));
    row
}

fn credit_link_to_json(credit: &CreditLink) -> Json {
    let mut row = Json::obj();
    row.set("relation_id", opt_str(&credit.relation_id));
    row.set("role_id", opt_str(&credit.role_id));
    row.set("role", credit.role.clone().into());
    row.set("direction", opt_str(&credit.direction));
    row.set("artist_mbid", credit.artist_mbid.clone().into());
    row.set("artist_name", credit.artist_name.clone().into());
    row.set("credited_as", opt_str(&credit.credited_as));
    row.set(
        "attributes",
        Json::Arr(
            credit
                .attributes
                .iter()
                .map(credit_attribute_to_json)
                .collect(),
        ),
    );
    row.set("began", opt_str(&credit.began));
    row.set("ended", opt_str(&credit.ended));
    row.set("over", credit.over.map(Json::Bool).unwrap_or(Json::Null));
    row.set(
        "order",
        credit
            .order
            .map(|value| Json::Num(value as f64))
            .unwrap_or(Json::Null),
    );
    row
}

fn credit_attribute_from_json(row: &Json) -> Option<CreditAttribute> {
    Some(CreditAttribute {
        id: row.field_str("id"),
        name: row.field_str("name")?,
        value: row.field_str("value"),
        credited_as: row.field_str("credited_as"),
    })
}

fn credit_required_fields(row: &Json) -> Option<(&str, &str)> {
    Some((
        row.get("role")?.as_str()?,
        row.get("artist_mbid")?.as_str()?,
    ))
}

fn credit_link_from_json(row: &Json) -> Option<CreditLink> {
    let (role, artist_mbid) = credit_required_fields(row)?;
    Some(CreditLink {
        relation_id: row.field_str("relation_id"),
        role_id: row.field_str("role_id"),
        role: role.to_string(),
        direction: row.field_str("direction"),
        artist_mbid: artist_mbid.to_string(),
        artist_name: row.field_str("artist_name").unwrap_or_default(),
        credited_as: row.field_str("credited_as"),
        attributes: row
            .get("attributes")
            .and_then(Json::as_arr)
            .map(|rows| rows.iter().filter_map(credit_attribute_from_json).collect())
            .unwrap_or_default(),
        began: row.field_str("began"),
        ended: row.field_str("ended"),
        over: row.field_optional_bool("over"),
        order: row.field_u32("order"),
    })
}

fn readable_relationship_fields(
    row: &Json,
    text: &[&str],
    flags: &[&str],
    orders: &[&str],
) -> bool {
    use crate::store::stored_fields;
    // Missing/null optional fields retain their legacy meaning. A supplied
    // wrong type must not disappear from an answer declared complete.
    stored_fields(
        row,
        text,
        |value| value.as_str().is_some(),
        "invalid relationship text",
    )
    .is_ok()
        && stored_fields(
            row,
            flags,
            |value| value.as_bool().is_some(),
            "invalid relationship flag",
        )
        .is_ok()
        && stored_fields(
            row,
            orders,
            |value| value.as_u32().is_some(),
            "invalid relationship order",
        )
        .is_ok()
}

fn readable_membership_snapshot(facts: &Json) -> bool {
    facts.get("members").is_none_or(|members| {
        members.as_arr().is_some_and(|rows| {
            rows.iter().all(|member| {
                member.get("mbid").and_then(Json::as_str).is_some()
                    && readable_relationship_fields(
                        member,
                        &[
                            "relation_id",
                            "role_id",
                            "direction",
                            "name",
                            "kind",
                            "credited_as",
                            "began",
                            "ended",
                        ],
                        &["over"],
                        &[],
                    )
                    && matches!(
                        member.get("side").and_then(Json::as_str),
                        Some("player" | "group")
                    )
                    && member.get("attributes").is_none_or(|attributes| {
                        attributes.as_arr().is_some_and(|values| {
                            values.iter().all(|value| value.as_str().is_some())
                        })
                    })
            })
        })
    })
}

fn readable_credit_snapshot(facts: &Json, kind: EntityKind) -> bool {
    let readable_attributes = |value: &Json| {
        value.get("attributes").is_none_or(|attributes| {
            attributes.as_arr().is_some_and(|rows| {
                rows.iter().all(|row| {
                    row.get("name").and_then(Json::as_str).is_some()
                        && readable_relationship_fields(
                            row,
                            &["id", "value", "credited_as"],
                            &[],
                            &[],
                        )
                })
            })
        })
    };
    let readable_credits = |value: &Json| {
        value.get("credits").is_none_or(|credits| {
            credits.as_arr().is_some_and(|rows| {
                rows.iter().all(|row| {
                    credit_required_fields(row).is_some()
                        && readable_relationship_fields(
                            row,
                            &[
                                "relation_id",
                                "role_id",
                                "direction",
                                "artist_name",
                                "credited_as",
                                "began",
                                "ended",
                            ],
                            &["over"],
                            &["order"],
                        )
                        && readable_attributes(row)
                })
            })
        })
    };
    readable_credits(facts)
        && (kind != EntityKind::Track
            || facts.get("works").is_none_or(|works| {
                works.as_arr().is_some_and(|rows| {
                    rows.iter().all(|work| {
                        work.get("mbid").and_then(Json::as_str).is_some()
                            && readable_relationship_fields(
                                work,
                                &[
                                    "title",
                                    "relation_id",
                                    "relation_type",
                                    "relation_type_id",
                                    "direction",
                                ],
                                &[],
                                &[],
                            )
                            && readable_attributes(work)
                            && readable_credits(work)
                            && work.get("parents").is_none_or(|parents| {
                                parents.as_arr().is_some_and(|rows| {
                                    rows.iter().all(|parent| {
                                        parent.get("mbid").and_then(Json::as_str).is_some()
                                            && readable_relationship_fields(
                                                parent,
                                                &[
                                                    "title",
                                                    "relation_id",
                                                    "relation_type_id",
                                                    "direction",
                                                ],
                                                &[],
                                                &["order"],
                                            )
                                            && readable_attributes(parent)
                                    })
                                })
                            })
                    })
                })
            }))
}

/// The document: a version, and one array of records.
pub fn to_json(sources: &Sources) -> Json {
    let mut root = Json::obj();
    root.set("format_version", SOURCES_FORMAT_VERSION.into());
    // A null review saved now is unscoped. An unrelated snapshot added later
    // must not give it authority during the legacy migration.
    root.set("recording_review_ids_explicit", true.into());
    let recording_review_ids: BTreeMap<_, _> = sources
        .reviews
        .iter()
        .filter(|review| review.entity.kind == EntityKind::Track && review.source == MUSICBRAINZ)
        .filter_map(|review| {
            let id = review.source_id.as_deref()?;
            Some((
                (review.entity.key.as_str(), crate::musicbrainz::id_key(id)),
                id,
            ))
        })
        .collect();

    let records: Vec<Json> = sources
        .records
        .iter()
        .map(|r| {
            let mut o = Json::obj();
            o.set("entity", r.entity().to_token().into());
            o.set("source", r.source.clone().into());
            // Older v2 readers match decisions against the record header.
            // Give a reviewed legacy recording its decision's exact spelling
            // without materializing unrelated or unreviewed identities.
            let source_id = r.source_id.as_deref().or_else(|| {
                let id = r.musicbrainz_recording_identity()?;
                recording_review_ids
                    .get(&(r.key.as_str(), crate::musicbrainz::id_key(id)))
                    .copied()
            });
            o.set("source_id", source_id.map_or(Json::Null, Json::from));
            o.set("fetched_at", r.fetched_at.into());
            match r.confidence {
                Confidence::Identified => o.set("confidence", "identified".into()),
                Confidence::Matched(score) => {
                    o.set("confidence", "matched".into());
                    o.set("score", u32::from(score).into());
                }
            }
            let mut facts = Json::obj();
            match &r.facts {
                Facts::Track(t) => {
                    facts.set("recording", opt_str(&t.recording));
                    facts.set("acoustid_query", opt_str(&t.acoustid_query));
                    facts.set(
                        "score",
                        match t.score {
                            Some(per_cent) => u32::from(per_cent).into(),
                            None => Json::Null,
                        },
                    );
                    facts.set("title", opt_str(&t.title));
                    facts.set("artists", strings(&t.artists));
                    facts.set("album", opt_str(&t.album));
                    facts.set("relationships_complete", t.relationships_complete.into());
                    if let Some(id) = &t.relationships_for {
                        facts.set("relationships_for", id.clone().into());
                    }
                    facts.set(
                        "credits",
                        Json::Arr(t.credits.iter().map(credit_link_to_json).collect()),
                    );
                    facts.set(
                        "works",
                        Json::Arr(
                            t.works
                                .iter()
                                .map(|work| {
                                    let mut row = Json::obj();
                                    row.set("mbid", work.mbid.clone().into());
                                    row.set("title", work.title.clone().into());
                                    if work.credit_only {
                                        row.set("credit_only", true.into());
                                    }
                                    row.set("relation_id", opt_str(&work.relation_id));
                                    row.set("relation_type", opt_str(&work.relation_type));
                                    row.set("relation_type_id", opt_str(&work.relation_type_id));
                                    row.set("direction", opt_str(&work.direction));
                                    row.set(
                                        "attributes",
                                        Json::Arr(
                                            work.attributes
                                                .iter()
                                                .map(credit_attribute_to_json)
                                                .collect(),
                                        ),
                                    );
                                    row.set(
                                        "credits",
                                        Json::Arr(
                                            work.credits.iter().map(credit_link_to_json).collect(),
                                        ),
                                    );
                                    row.set(
                                        "parents",
                                        Json::Arr(
                                            work.parents
                                                .iter()
                                                .map(|parent| {
                                                    let mut part = Json::obj();
                                                    part.set("mbid", parent.mbid.clone().into());
                                                    part.set("title", parent.title.clone().into());
                                                    part.set(
                                                        "relation_id",
                                                        opt_str(&parent.relation_id),
                                                    );
                                                    part.set(
                                                        "relation_type_id",
                                                        opt_str(&parent.relation_type_id),
                                                    );
                                                    part.set(
                                                        "direction",
                                                        opt_str(&parent.direction),
                                                    );
                                                    part.set(
                                                        "attributes",
                                                        Json::Arr(
                                                            parent
                                                                .attributes
                                                                .iter()
                                                                .map(credit_attribute_to_json)
                                                                .collect(),
                                                        ),
                                                    );
                                                    part.set("order", parent.order.into());
                                                    part
                                                })
                                                .collect(),
                                        ),
                                    );
                                    row
                                })
                                .collect(),
                        ),
                    );
                }
                Facts::Artist(a) => {
                    if !a.summary_languages.is_empty() {
                        facts.set("summary_languages", strings(&a.summary_languages));
                    }
                    if let Some(id) = &a.lookup_mbid {
                        facts.set("lookup_mbid", id.clone().into());
                    }
                    facts.set("relationships_complete", a.relationships_complete.into());
                    facts.set("area", opt_str(&a.area));
                    facts.set("country_code", opt_str(&a.country_code));
                    facts.set("began", opt_str(&a.began));
                    facts.set("ended", opt_str(&a.ended));
                    facts.set(
                        "active",
                        match a.active {
                            Some(active) => Json::Bool(active),
                            None => Json::Null,
                        },
                    );
                    facts.set("kind", opt_str(&a.kind));
                    facts.set("disambiguation", opt_str(&a.disambiguation));
                    facts.set("genres", strings(&a.genres));
                    facts.set("aliases", strings(&a.aliases));
                    if let Some(name) = &a.sort_name {
                        facts.set("sort_name", name.clone().into());
                    }
                    facts.set("wikidata", opt_str(&a.wikidata));
                    facts.set("discogs", opt_str(&a.discogs));
                    facts.set("homepage", opt_str(&a.homepage));
                    // Written as an array of objects rather than a flat list
                    // of identifiers: a reader shown "you are missing three
                    // albums" needs their titles and years, and re-fetching
                    // them from the identifiers would be a request per album
                    // for something already known.
                    facts.set(
                        "discography",
                        Json::Arr(
                            a.discography
                                .iter()
                                .map(|known| {
                                    let mut o = Json::obj();
                                    o.set("mbid", known.mbid.clone().into());
                                    o.set("title", known.title.clone().into());
                                    o.set("first_released", opt_str(&known.first_released));
                                    o.set("primary_type", opt_str(&known.primary_type));
                                    o.set("secondary_types", strings(&known.secondary_types));
                                    o
                                })
                                .collect(),
                        ),
                    );
                    if let Some(at) = a.discography_fetched_at {
                        facts.set("discography_fetched_at", at.into());
                    }
                    facts.set(
                        "members",
                        Json::Arr(
                            a.members
                                .iter()
                                .map(|m| {
                                    let mut o = Json::obj();
                                    o.set("relation_id", opt_str(&m.relation_id));
                                    o.set("role_id", opt_str(&m.role_id));
                                    o.set("direction", opt_str(&m.direction));
                                    o.set("mbid", m.mbid.clone().into());
                                    o.set("name", m.name.clone().into());
                                    o.set("credited_as", opt_str(&m.credited_as));
                                    // Spelt out rather than written as a flag:
                                    // a hand-editable file where the direction
                                    // is `true` is a file nobody can correct.
                                    o.set(
                                        "side",
                                        match m.side {
                                            Side::Player => "player",
                                            Side::Group => "group",
                                        }
                                        .into(),
                                    );
                                    o.set("kind", m.kind.clone().into());
                                    o.set("attributes", strings(&m.attributes));
                                    o.set("began", opt_str(&m.began));
                                    o.set("ended", opt_str(&m.ended));
                                    o.set(
                                        "over",
                                        match m.over {
                                            Some(over) => Json::Bool(over),
                                            None => Json::Null,
                                        },
                                    );
                                    o
                                })
                                .collect(),
                        ),
                    );
                    facts.set(
                        "summary",
                        match &a.summary {
                            // Written as one object for the same reason it is
                            // read as one: a document cannot carry the words
                            // without the credit either.
                            Some(prose) => {
                                let mut o = Json::obj();
                                o.set("text", prose.text.clone().into());
                                o.set("url", prose.url.clone().into());
                                o.set("lang", prose.lang.clone().into());
                                o.set("licence", prose.licence.clone().into());
                                o
                            }
                            None => Json::Null,
                        },
                    );
                    facts.set(
                        "portrait",
                        match &a.portrait {
                            Some(picture) => {
                                let mut o = Json::obj();
                                o.set("url", picture.url.clone().into());
                                o
                            }
                            None => Json::Null,
                        },
                    );
                    facts.set(
                        "logo",
                        match &a.logo {
                            Some(picture) => {
                                let mut o = Json::obj();
                                o.set("url", picture.url.clone().into());
                                o
                            }
                            None => Json::Null,
                        },
                    );
                }
                Facts::Release(rel) => {
                    if let Some(id) = &rel.lookup_mbid {
                        facts.set("lookup_mbid", id.clone().into());
                    }
                    facts.set("primary_type", opt_str(&rel.primary_type));
                    facts.set(
                        "secondary_types",
                        Json::Arr(
                            rel.secondary_types
                                .iter()
                                .map(|t| Json::Str(t.clone()))
                                .collect(),
                        ),
                    );
                    facts.set("first_released", opt_str(&rel.first_released));
                    facts.set("label", opt_str(&rel.label));
                    facts.set("label_mbid", opt_str(&rel.label_mbid));
                    facts.set("cover_art", opt_str(&rel.cover_art));
                    facts.set("edition_mbid", opt_str(&rel.edition_mbid));
                    if let Some(id) = &rel.edition_lookup_mbid {
                        facts.set("edition_lookup_mbid", id.clone().into());
                    }
                    facts.set(
                        "credits",
                        Json::Arr(rel.credits.iter().map(credit_link_to_json).collect()),
                    );
                    facts.set("relationships_complete", rel.relationships_complete.into());
                }
                Facts::Label(label) => {
                    if !label.summary_languages.is_empty() {
                        facts.set("summary_languages", strings(&label.summary_languages));
                    }
                    if let Some(id) = &label.lookup_mbid {
                        facts.set("lookup_mbid", id.clone().into());
                    }
                    facts.set("wikidata", opt_str(&label.wikidata));
                    facts.set("discogs", opt_str(&label.discogs));
                    facts.set("summary_markup", opt_str(&label.summary_markup));
                    facts.set(
                        "summary",
                        match &label.summary {
                            Some(prose) => {
                                let mut o = Json::obj();
                                o.set("text", prose.text.clone().into());
                                o.set("url", prose.url.clone().into());
                                o.set("lang", prose.lang.clone().into());
                                o.set("licence", prose.licence.clone().into());
                                o
                            }
                            None => Json::Null,
                        },
                    );
                    facts.set(
                        "logo",
                        match &label.logo {
                            Some(picture) => {
                                let mut o = Json::obj();
                                o.set("url", picture.url.clone().into());
                                o
                            }
                            None => Json::Null,
                        },
                    );
                }
            }
            o.set("facts", facts);
            o
        })
        .collect();
    root.set("records", Json::Arr(records));
    root.set(
        "reviews",
        Json::Arr(
            sources
                .reviews
                .iter()
                .map(|review| {
                    let mut row = Json::obj();
                    row.set("entity", review.entity.to_token().into());
                    row.set("source", review.source.clone().into());
                    row.set("source_id", opt_str(&review.source_id));
                    row.set(
                        "decision",
                        match review.decision {
                            ReviewDecision::Accepted => "accepted",
                            ReviewDecision::Rejected => "rejected",
                        }
                        .into(),
                    );
                    row.set("reviewed_at", review.reviewed_at.into());
                    row
                })
                .collect(),
        ),
    );
    root.set(
        "credit_exclusions",
        Json::Arr(
            sources
                .credit_exclusions
                .iter()
                .map(|decision| {
                    let mut row = Json::obj();
                    row.set("source", decision.relation.source.to_token().into());
                    row.set("relation", decision.relation.kind.clone().into());
                    row.set("target", decision.relation.target.to_token().into());
                    row.set("provenance", decision.relation.provenance.clone().into());
                    row.set("source_id", opt_str(&decision.relation.source_id));
                    row.set("excluded_at", decision.excluded_at.into());
                    row
                })
                .collect(),
        ),
    );
    root
}

fn read_summary_languages(facts: Option<&Json>) -> Result<Vec<String>, crate::store::StoreError> {
    use crate::store::StoreError;
    let Some(value) = facts.and_then(|facts| facts.get("summary_languages")) else {
        return Ok(Vec::new());
    };
    let rows = value
        .as_arr()
        .ok_or(StoreError::Invalid("summary languages must be an array"))?;
    if rows.len() > 2 {
        return Err(StoreError::Invalid("too many summary languages"));
    }
    let mut languages = Vec::new();
    for row in rows {
        let code = row
            .as_str()
            .filter(|code| code.len() == 2 && code.bytes().all(|byte| byte.is_ascii_lowercase()))
            .ok_or(StoreError::Invalid("invalid summary language"))?;
        if languages.iter().any(|previous| previous == code) {
            return Err(StoreError::Invalid("duplicate summary language"));
        }
        languages.push(code.to_string());
    }
    if !languages.is_empty()
        && let Some(summary) = facts
            .and_then(|facts| facts.get("summary"))
            .filter(|summary| !matches!(summary, Json::Null))
    {
        // A completed lookup must not turn unreadable prose into a cached
        // absence, or reuse another language's answer for this preference.
        if ["text", "url", "licence"].iter().any(|field| {
            summary
                .field_str(field)
                .is_none_or(|value| value.trim().is_empty())
        }) || !summary
            .field_str("lang")
            .is_some_and(|language| languages.contains(&language))
        {
            return Err(StoreError::Invalid("inconsistent completed summary"));
        }
    }
    Ok(languages)
}

fn read_source_id(row: &Json) -> Result<Option<String>, crate::store::StoreError> {
    match row.get("source_id") {
        None | Some(Json::Null) => Ok(None),
        Some(Json::Str(id)) => Ok(Some(id.clone())),
        _ => Err(crate::store::StoreError::Invalid(
            "source identity must be a string or null",
        )),
    }
}

fn migrate_legacy_recording_reviews(sources: &mut Sources) {
    let recordings: BTreeMap<_, _> = sources
        .records
        .iter()
        .filter(|record| record.source_id.is_none())
        .filter_map(|record| {
            Some((
                record.key.as_str(),
                record.musicbrainz_recording_identity()?,
            ))
        })
        .collect();
    let exact: BTreeSet<_> = sources
        .reviews
        .iter()
        .filter(|review| review.entity.kind == EntityKind::Track && review.source == MUSICBRAINZ)
        .filter_map(|review| {
            let (&key, &id) = recordings.get_key_value(review.entity.key.as_str())?;
            same_source_id(MUSICBRAINZ, review.source_id.as_deref(), Some(id)).then_some(key)
        })
        .collect();
    sources.reviews.retain_mut(|review| {
        if review.entity.kind == EntityKind::Track
            && review.source == MUSICBRAINZ
            && review.source_id.is_none()
            && let Some(&id) = recordings.get(review.entity.key.as_str())
        {
            if exact.contains(review.entity.key.as_str()) {
                return false;
            }
            review.source_id = Some(id.to_owned());
        }
        true
    });
}

/// Reads back what [`to_json`] wrote.
///
/// Unknown versions are refused rather than read approximately. Version 1 is
/// the one explicit migration: its record shape is unchanged and it simply
/// predates the `reviews` array.
///
/// Malformed tables, unreadable facts objects for supported entities and
/// duplicate entity/source snapshots are refused so a subsequent save cannot
/// discard data or preserve an arbitrary first answer.
/// An unreadable confidence remains evidence with a zero-score match, never
/// an inferred exact attachment.
pub fn from_json(value: &Json) -> Result<Sources, crate::store::StoreError> {
    use crate::store::StoreError;
    let found = value.field_u32("format_version").unwrap_or(0);
    // Version 1 had no review decisions. It migrates losslessly to an empty
    // review list; every other unknown shape is refused.
    if found != 1 && found != SOURCES_FORMAT_VERSION {
        return Err(StoreError::Version {
            found,
            expected: SOURCES_FORMAT_VERSION,
        });
    }
    let recording_review_ids_explicit = match value.get("recording_review_ids_explicit") {
        None => false,
        Some(Json::Bool(explicit)) => *explicit,
        _ => {
            return Err(StoreError::Invalid(
                "recording review identity marker must be boolean",
            ));
        }
    };

    if value.get("records").and_then(Json::as_arr).is_none() {
        return Err(StoreError::Invalid("source records must be an array"));
    }
    for table in ["reviews", "credit_exclusions"] {
        if let Some(rows) = value.get(table) {
            let rows = rows
                .as_arr()
                .ok_or(StoreError::Invalid("source tables must be arrays"))?;
            if found == 1 && !rows.is_empty() {
                return Err(StoreError::Invalid(
                    "version 1 source documents cannot contain review or credit exclusion decisions",
                ));
            }
        }
    }

    let mut sources = Sources::default();
    let mut record_keys = std::collections::BTreeSet::new();
    let rows = value.get("records").and_then(Json::as_arr).unwrap_or(&[]);
    for row in rows {
        // Unknown and unsupported entity kinds stay outside this reader.
        // A supported snapshot must retain its facts object: manufacturing
        // defaults from an unreadable container would erase an earlier claim.
        let token = row
            .get("entity")
            .and_then(Json::as_str)
            .filter(|token| {
                token
                    .split_once(':')
                    .is_some_and(|(kind, _)| !kind.trim().is_empty())
            })
            .ok_or(StoreError::Invalid(
                "source record must name a readable entity",
            ))?;
        let Some(entity) = EntityRef::parse_token(token) else {
            continue;
        };
        let facts = row.get("facts");
        if matches!(
            entity.kind,
            EntityKind::Artist | EntityKind::Release | EntityKind::Track | EntityKind::Label
        ) && !matches!(facts, Some(Json::Obj(_)))
        {
            return Err(StoreError::Invalid("source facts must be an object"));
        }
        if entity.kind == EntityKind::Release
            && row.get("source").and_then(Json::as_str) == Some(MUSICBRAINZ)
            && let Some(facts) = facts
        {
            crate::store::stored_fields(
                facts,
                &["edition_mbid", "edition_lookup_mbid", "lookup_mbid"],
                |value| value.as_str().is_some(),
                "MusicBrainz release selectors must be strings or null",
            )?;
            // Legacy source documents could encode an absent list as null.
            let secondary = facts
                .get("secondary_types")
                .filter(|value| !matches!(value, Json::Null));
            if !KnownRelease::readable_types(facts.get("primary_type"), secondary) {
                return Err(StoreError::Invalid(
                    "MusicBrainz release types must be readable",
                ));
            }
        }
        let relationships_complete = if matches!(
            entity.kind,
            EntityKind::Artist | EntityKind::Track | EntityKind::Release
        ) {
            match facts.and_then(|f| f.get("relationships_complete")) {
                None => false,
                Some(Json::Bool(value)) => *value,
                _ => {
                    return Err(StoreError::Invalid(
                        "source relationship marker must be boolean",
                    ));
                }
            }
        } else {
            false
        };
        if entity.kind == EntityKind::Artist
            && relationships_complete
            && facts.is_some_and(|facts| !readable_membership_snapshot(facts))
        {
            return Err(StoreError::Invalid(
                "completed membership collections must be readable",
            ));
        }
        if matches!(entity.kind, EntityKind::Track | EntityKind::Release)
            && relationships_complete
            && facts.is_some_and(|facts| !readable_credit_snapshot(facts, entity.kind))
        {
            return Err(StoreError::Invalid(
                "completed credit collections must be readable",
            ));
        }
        if entity.kind == EntityKind::Track
            && facts
                .and_then(|facts| facts.get("works"))
                .and_then(Json::as_arr)
                .is_some_and(|works| {
                    works.iter().any(|work| {
                        work.get("credit_only")
                            .is_some_and(|value| value.as_bool().is_none())
                    })
                })
        {
            return Err(StoreError::Invalid(
                "work credit scope marker must be boolean",
            ));
        }
        let facts = match entity.kind {
            EntityKind::Artist => Facts::Artist(ArtistFacts {
                lookup_mbid: facts.and_then(|f| f.field_str("lookup_mbid")),
                relationships_complete,
                area: facts.and_then(|f| f.field_str("area")),
                // Absent from every record written before this field existed,
                // which is exactly what `Option` is for: those artists keep
                // their country and simply cannot be reached by its code
                // until the next fetch.
                country_code: facts.and_then(|f| f.field_str("country_code")),
                began: facts.and_then(|f| f.field_str("began")),
                ended: facts.and_then(|f| f.field_str("ended")),
                active: facts.and_then(|f| f.field_optional_bool("active")),
                kind: facts.and_then(|f| f.field_str("kind")),
                disambiguation: facts.and_then(|f| f.field_str("disambiguation")),
                genres: facts.map(|f| read_strings(f, "genres")).unwrap_or_default(),
                aliases: facts
                    .map(|f| read_strings(f, "aliases"))
                    .unwrap_or_default(),
                sort_name: facts.and_then(|f| f.field_str("sort_name")),
                wikidata: facts.and_then(|f| f.field_str("wikidata")),
                discogs: facts.and_then(|f| f.field_str("discogs")),
                homepage: facts.and_then(|f| f.field_str("homepage")),
                // An unreadable list is not a complete answer: retaining only
                // its valid rows would skip a retry through legacy caching.
                discography: facts
                    .and_then(readable_discography_rows)
                    .map(|rows| {
                        rows.iter()
                            .filter_map(|row| {
                                Some(KnownRelease {
                                    mbid: row.field_str("mbid")?,
                                    title: row.field_str("title").unwrap_or_default(),
                                    first_released: row.field_str("first_released"),
                                    primary_type: row.field_str("primary_type"),
                                    secondary_types: read_strings(row, "secondary_types"),
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
                // A timestamp alone cannot turn missing or unreadable rows
                // into a successful empty answer. Older lists need no marker.
                discography_fetched_at: facts
                    .and_then(|f| f.get("discography_fetched_at"))
                    .and_then(Json::as_u64)
                    .filter(|&at| i64::try_from(at).is_ok())
                    .filter(|_| facts.and_then(readable_discography_rows).is_some()),
                members: facts
                    .and_then(|f| f.get("members"))
                    .and_then(Json::as_arr)
                    .map(|rows| {
                        rows.iter()
                            .filter_map(|row| {
                                // No identifier and no direction, no
                                // membership: a name alone cannot say which
                                // end of the relation it is, and guessing
                                // would put a band among a person's members.
                                Some(Membership {
                                    relation_id: row.field_str("relation_id"),
                                    role_id: row.field_str("role_id"),
                                    direction: row.field_str("direction"),
                                    mbid: row.field_str("mbid")?,
                                    name: row.field_str("name").unwrap_or_default(),
                                    credited_as: row.field_str("credited_as"),
                                    side: match row.field_str("side")?.as_str() {
                                        "player" => Side::Player,
                                        "group" => Side::Group,
                                        _ => return None,
                                    },
                                    kind: row.field_str("kind").unwrap_or_default(),
                                    attributes: read_strings(row, "attributes"),
                                    began: row.field_str("began"),
                                    ended: row.field_str("ended"),
                                    over: row.get("over").and_then(Json::as_bool),
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
                // All four or none: a row that lost its attribution somewhere
                // is a row this build will not repeat.
                summary_languages: read_summary_languages(facts)?,
                summary: facts.and_then(|f| f.get("summary")).and_then(|p| {
                    Some(Prose {
                        text: p.field_str("text")?,
                        url: p.field_str("url")?,
                        lang: p.field_str("lang")?,
                        licence: p.field_str("licence")?,
                    })
                }),
                // Absent from every record written before this field existed,
                // the same as `country_code` above: those artists simply have
                // not been asked for a portrait yet.
                portrait: facts.and_then(|f| f.get("portrait")).and_then(|p| {
                    Some(Picture {
                        url: p.field_str("url")?,
                    })
                }),
                // Same absence, same reason: not asked for a logo yet.
                logo: facts.and_then(|f| f.get("logo")).and_then(|p| {
                    Some(Picture {
                        url: p.field_str("url")?,
                    })
                }),
            }),
            EntityKind::Release => Facts::Release(ReleaseFacts {
                lookup_mbid: facts.and_then(|f| f.field_str("lookup_mbid")),
                primary_type: facts.and_then(|f| f.field_str("primary_type")),
                secondary_types: facts
                    .and_then(|f| f.get("secondary_types"))
                    .and_then(Json::as_arr)
                    .map(|a| a.iter().filter_map(Json::as_string).collect())
                    .unwrap_or_default(),
                first_released: facts.and_then(|f| f.field_str("first_released")),
                label: facts.and_then(|f| f.field_str("label")),
                label_mbid: facts.and_then(|f| f.field_str("label_mbid")),
                cover_art: facts.and_then(|f| f.field_str("cover_art")),
                edition_mbid: facts.and_then(|f| f.field_str("edition_mbid")),
                edition_lookup_mbid: facts.and_then(|f| f.field_str("edition_lookup_mbid")),
                credits: facts
                    .and_then(|f| f.get("credits"))
                    .and_then(Json::as_arr)
                    .map(|rows| rows.iter().filter_map(credit_link_from_json).collect())
                    .unwrap_or_default(),
                relationships_complete,
            }),
            EntityKind::Track => Facts::Track(TrackFacts {
                recording: facts.and_then(|f| f.field_str("recording")),
                acoustid_query: facts.and_then(|f| f.field_str("acoustid_query")),
                // Read back as a percentage and clamped, so a hand-edited
                // file cannot put 4000 % beside somebody's tags.
                score: facts
                    .and_then(|f| f.field_u32("score"))
                    .map(|value| value.min(100) as u8),
                title: facts.and_then(|f| f.field_str("title")),
                artists: facts
                    .map(|f| read_strings(f, "artists"))
                    .unwrap_or_default(),
                album: facts.and_then(|f| f.field_str("album")),
                credits: facts
                    .and_then(|f| f.get("credits"))
                    .and_then(Json::as_arr)
                    .map(|rows| rows.iter().filter_map(credit_link_from_json).collect())
                    .unwrap_or_default(),
                relationships_complete,
                relationships_for: facts
                    .and_then(|f| f.field_str("relationships_for"))
                    .filter(|id| !id.trim().is_empty()),
                works: facts
                    .and_then(|f| f.get("works"))
                    .and_then(Json::as_arr)
                    .map(|rows| {
                        rows.iter()
                            .filter_map(|work| {
                                Some(WorkLink {
                                    mbid: work.field_str("mbid")?,
                                    title: work.field_str("title").unwrap_or_default(),
                                    credit_only: work.field_bool("credit_only"),
                                    relation_id: work.field_str("relation_id"),
                                    relation_type: work.field_str("relation_type"),
                                    relation_type_id: work.field_str("relation_type_id"),
                                    direction: work.field_str("direction"),
                                    attributes: work
                                        .get("attributes")
                                        .and_then(Json::as_arr)
                                        .map(|rows| {
                                            rows.iter()
                                                .filter_map(credit_attribute_from_json)
                                                .collect()
                                        })
                                        .unwrap_or_default(),
                                    credits: work
                                        .get("credits")
                                        .and_then(Json::as_arr)
                                        .map(|rows| {
                                            rows.iter().filter_map(credit_link_from_json).collect()
                                        })
                                        .unwrap_or_default(),
                                    parents: work
                                        .get("parents")
                                        .and_then(Json::as_arr)
                                        .map(|rows| {
                                            rows.iter()
                                                .filter_map(|parent| {
                                                    Some(WorkParentLink {
                                                        mbid: parent.field_str("mbid")?,
                                                        title: parent
                                                            .field_str("title")
                                                            .unwrap_or_default(),
                                                        relation_id: parent
                                                            .field_str("relation_id"),
                                                        relation_type_id: parent
                                                            .field_str("relation_type_id"),
                                                        direction: parent.field_str("direction"),
                                                        attributes: parent
                                                            .get("attributes")
                                                            .and_then(Json::as_arr)
                                                            .map(|rows| {
                                                                rows.iter()
                                                                    .filter_map(
                                                                        credit_attribute_from_json,
                                                                    )
                                                                    .collect()
                                                            })
                                                            .unwrap_or_default(),
                                                        order: parent.field_u32("order"),
                                                    })
                                                })
                                                .collect()
                                        })
                                        .unwrap_or_default(),
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
            }),
            EntityKind::Label => Facts::Label(LabelFacts {
                lookup_mbid: facts.and_then(|f| f.field_str("lookup_mbid")),
                wikidata: facts.and_then(|f| f.field_str("wikidata")),
                discogs: facts.and_then(|f| f.field_str("discogs")),
                summary_markup: facts.and_then(|f| f.field_str("summary_markup")),
                summary_languages: read_summary_languages(facts)?,
                summary: facts.and_then(|f| f.get("summary")).and_then(|p| {
                    Some(Prose {
                        text: p.field_str("text")?,
                        url: p.field_str("url")?,
                        lang: p.field_str("lang")?,
                        licence: p.field_str("licence")?,
                    })
                }),
                logo: facts.and_then(|f| f.get("logo")).and_then(|p| {
                    Some(Picture {
                        url: p.field_str("url")?,
                    })
                }),
            }),
            _ => continue,
        };

        let confidence = match row.field_str("confidence").as_deref() {
            Some("matched") => Confidence::matched(
                row.field_u32("score")
                    .unwrap_or(0)
                    .try_into()
                    .unwrap_or(u8::MAX),
            ),
            Some("identified") => Confidence::Identified,
            // Preserve the evidence, but a missing or unknown confidence
            // cannot prove the exact attachment required for navigation.
            _ => Confidence::matched(0),
        };

        let source = match row.get("source") {
            None => String::new(),
            Some(Json::Str(source)) => source.clone(),
            _ => return Err(StoreError::Invalid("source provider must be a string")),
        };
        if !record_keys.insert((entity.kind, entity.key.clone(), source.clone())) {
            return Err(StoreError::Invalid("duplicate source records"));
        }

        sources.records.push(SourceRecord {
            key: entity.key,
            source,
            source_id: read_source_id(row)?,
            fetched_at: row.field_u64("fetched_at").unwrap_or(0),
            confidence,
            facts,
        });
    }
    if found >= 2 {
        for row in value.get("reviews").and_then(Json::as_arr).unwrap_or(&[]) {
            crate::store::stored_fields(
                row,
                &["reviewed_at"],
                |value| value.as_u64().is_some(),
                "invalid source review date",
            )?;
            let Some(entity) = row
                .field_str("entity")
                .and_then(|token| EntityRef::parse_token(&token))
            else {
                return Err(StoreError::Invalid(
                    "source review must name a readable entity",
                ));
            };
            let decision = match row.field_str("decision").as_deref() {
                Some("accepted") => ReviewDecision::Accepted,
                Some("rejected") => ReviewDecision::Rejected,
                _ => {
                    return Err(StoreError::Invalid(
                        "source review must contain a supported decision",
                    ));
                }
            };
            if sources.set_review(SourceReview {
                entity,
                source: row
                    .field_str("source")
                    .ok_or(StoreError::Invalid("source review must name its provider"))?,
                source_id: read_source_id(row)?,
                decision,
                reviewed_at: row.field_u64("reviewed_at").unwrap_or(0),
            }) {
                return Err(StoreError::Invalid("duplicate source reviews"));
            }
        }
        let mut exclusion_keys = BTreeSet::new();
        for row in value
            .get("credit_exclusions")
            .and_then(Json::as_arr)
            .unwrap_or(&[])
        {
            crate::store::stored_fields(
                row,
                &["excluded_at"],
                |value| value.as_u64().is_some(),
                "invalid credit exclusion date",
            )?;
            let (Some(source), Some(kind), Some(target), Some(provenance)) = (
                row.field_str("source")
                    .and_then(|value| EntityRef::parse_token(&value)),
                row.field_str("relation"),
                row.field_str("target")
                    .and_then(|value| EntityRef::parse_token(&value)),
                row.field_str("provenance"),
            ) else {
                return Err(StoreError::Invalid(
                    "source credit exclusions must contain readable relationships",
                ));
            };
            if !kind.starts_with("credit:") {
                return Err(StoreError::Invalid(
                    "source credit exclusions must describe credits",
                ));
            }
            let relation = RelationRef {
                source,
                kind,
                target,
                provenance,
                source_id: read_source_id(row)?,
            };
            if !exclusion_keys.insert(relation.clone()) {
                return Err(StoreError::Invalid("duplicate credit exclusions"));
            }
            sources.credit_exclusions.push(CreditExclusion {
                relation,
                excluded_at: row.field_u64("excluded_at").unwrap_or(0),
            });
        }
        if !recording_review_ids_explicit {
            migrate_legacy_recording_reviews(&mut sources);
        }
    }
    Ok(sources)
}

#[cfg(test)]
#[path = "sources_tests.rs"]
mod tests;
