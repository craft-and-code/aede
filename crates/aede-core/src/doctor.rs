//! Library diagnosis.
//!
//! A real library is always damaged: missing tags, duplicates, incomplete
//! albums, mixed editions. This module brings them to light without changing
//! anything — automatic correction will come later, and will have to be
//! reversible.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use crate::model::{self, Catalog, Id};
use crate::sources::EditionSources;
use crate::text;

/// How much a problem hurts, from the most serious to the least.
///
/// The declaration order is the order of the report: the derived comparison puts `Error` before
/// `Warning` before `Info`, and [`diagnose`] sorts on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    /// Points at a file that may not play as recorded (damage, no duration).
    Error,
    /// Degrades browsing or ranking.
    Warning,
    /// Plain completeness remark.
    Info,
}

impl Severity {
    /// Short lowercase name of the level, meant to prefix a report line or to filter on.
    pub fn label(self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Info => "info",
        }
    }
}

/// Nature of a problem found in the library, independent of the file it was found on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum IssueKind {
    /// No title in the track metadata, so a fallback is displayed.
    MissingTitle,
    /// No artist in the tags, so the track hangs off no discography.
    MissingArtist,
    /// The track could not be attached to a catalogue release.
    MissingAlbum,
    /// No usable year, which leaves the track out of any chronological ordering.
    MissingDate,
    /// No track number, so playback order within the album cannot be guaranteed.
    MissingTrackNumber,
    /// Duration could not be read, which usually points at a truncated or corrupted file.
    MissingDuration,
    /// Same artist and title heard again at a near-identical duration. Usually one recording kept
    /// on several releases, which is ordinary.
    DuplicateTrack,
    /// Matching acoustic fingerprints, a perceptual hint independent of tags.
    SameAudio,
    /// A whole album is present twice, in the same quality: one of the two copies is dead weight.
    DuplicateAlbum,
    /// The same album is kept in two encodings. Not a defect — worth knowing.
    OtherEdition,
    /// A decoder found the audio no longer matches the MD5 the file carries.
    Md5Mismatch,
    /// Tracks missing from a disc, the sign of a rip left unfinished — whether
    /// they are gaps in the numbering or a tail short of the announced total.
    IncompleteAlbum,
    /// One release mixes codecs or sample rates, which usually means it was assembled from
    /// different sources.
    MixedQuality,
    /// The release carries no cover art, neither embedded nor beside the files.
    MissingCover,
    /// The announced year falls outside the plausible range for a recording.
    SuspiciousYear,
    /// A checksum carried by the file does not match its contents: the audio
    /// has been damaged since it was written.
    DamagedAudio,
    /// Two artist rows that look like one musician written two ways.
    ///
    /// **Suggested, never applied**, and that is the whole design. A shared
    /// `MUSICBRAINZ_ARTISTID` merges two spellings with no heuristic at all;
    /// this is the other half of the problem — files that never met
    /// MusicBrainz — where nobody outside the owner of the disk can know the
    /// answer. Matching on a fragment of a name merges Angus Young with Neil
    /// Young, so what this does is put a pair in front of somebody who can
    /// tell, and name the command that acts on it.
    SameArtistMaybe,
    /// A source and the tags say different things about the same release.
    ///
    /// Reported, never resolved. Which of the two is right is not something
    /// this program can know — a tag may be wrong, and so may MusicBrainz —
    /// and the whole reason a fetched value is kept beside the tag rather than
    /// on top of it is that the disagreement stays visible and the user
    /// decides.
    SourceDisagrees,
    /// Two trusted external sources contradict one another.
    SourcesDisagree,
    /// An approximate attachment has not been accepted or rejected yet.
    SourceNeedsReview,
    /// An exact MusicBrainz identity contradicts the identifier in local tags.
    SourceIdentityConflict,
    /// A trusted recording identity exists, but its relationship pass has not
    /// completed, so credits and works may be missing.
    IncompleteSourceCredits,
    /// A personal note points to a relationship no longer in the current graph.
    OrphanedRelationAnnotation,
}

impl IssueKind {
    /// Weight given to this kind of problem, which fixes its rank in the report.
    pub fn severity(self) -> Severity {
        match self {
            IssueKind::MissingDuration | IssueKind::DamagedAudio | IssueKind::Md5Mismatch => {
                Severity::Error
            }
            IssueKind::MissingTitle
            | IssueKind::MissingArtist
            | IssueKind::MissingAlbum
            | IssueKind::SameAudio
            | IssueKind::DuplicateAlbum
            | IssueKind::IncompleteAlbum
            | IssueKind::SuspiciousYear => Severity::Warning,
            IssueKind::MissingDate
            | IssueKind::DuplicateTrack
            | IssueKind::MixedQuality
            | IssueKind::MissingTrackNumber
            | IssueKind::MissingCover
            | IssueKind::SourceDisagrees
            | IssueKind::SourcesDisagree
            | IssueKind::SourceNeedsReview
            | IssueKind::SourceIdentityConflict
            | IssueKind::IncompleteSourceCredits
            | IssueKind::OrphanedRelationAnnotation
            | IssueKind::SameArtistMaybe
            | IssueKind::OtherEdition => Severity::Info,
        }
    }

    /// Wording of the problem in one short phrase, ready to head a report line.
    pub fn label(self) -> &'static str {
        match self {
            IssueKind::SourceDisagrees => "source disagrees",
            IssueKind::SourcesDisagree => "sources disagree",
            IssueKind::SourceNeedsReview => "source claim needs review",
            IssueKind::SourceIdentityConflict => "source identity conflict",
            IssueKind::IncompleteSourceCredits => "source credits incomplete",
            IssueKind::OrphanedRelationAnnotation => "relation annotation is waiting",
            // "possibly", and the word is doing work: nothing here is a
            // finding, and a line reading "the same artist" would be a claim
            // this program has no way to make.
            IssueKind::SameArtistMaybe => "possibly one artist",
            IssueKind::MissingTitle => "missing title",
            IssueKind::MissingArtist => "missing artist",
            IssueKind::MissingAlbum => "missing album",
            IssueKind::MissingDate => "missing year",
            IssueKind::MissingTrackNumber => "missing track number",
            IssueKind::MissingDuration => "unreadable duration",
            IssueKind::DuplicateTrack => "likely duplicate",
            IssueKind::SameAudio => "matching acoustic fingerprint",
            IssueKind::DuplicateAlbum => "album present twice",
            IssueKind::OtherEdition => "album kept in two encodings",
            IssueKind::Md5Mismatch => "audio does not match its MD5",
            IssueKind::IncompleteAlbum => "incomplete album",
            IssueKind::MixedQuality => "mixed quality within an album",
            IssueKind::MissingCover => "missing cover art",
            IssueKind::SuspiciousYear => "implausible year",
            IssueKind::DamagedAudio => "damaged audio",
        }
    }
}

/// How many parts the file says the whole holds, if it says so at all.
///
/// One helper for two questions — how many tracks on this disc, how many discs
/// in this set — because they are the same question asked of two vocabularies,
/// and both are read the same way: a dedicated total field, or the trailing
/// half of a `9/12` written into the number itself, which many taggers do.
/// `field` names the total, `numbered` the field that may carry the pair.
///
/// The largest usable total across repeated values wins. A total must be
/// a complete integer; malformed values supply no evidence. The names are canonical
/// ones: `tags::canonical_key` has already folded `totaltracks`, `disctotal`
/// and the rest into a single spelling, so this must not keep a second list of
/// aliases that would then have to be maintained beside it.
fn announced(tags: &BTreeMap<String, Vec<String>>, field: &str, numbered: &str) -> Option<u32> {
    let values = |key: &str| tags.get(key).into_iter().flatten().map(String::as_str);
    let total = |value: &str| value.trim().parse::<u32>().ok();
    let from_pair = values(numbered)
        .filter_map(|value| value.split_once('/'))
        // `/12` declares a total without a position, but a malformed
        // supplied position is not evidence that the file declares 12 parts.
        .filter(|(index, _)| {
            let index = index.trim();
            index.is_empty() || index.parse::<u32>().is_ok()
        })
        .filter_map(|(_, value)| total(value));
    from_pair.chain(values(field).filter_map(total)).max()
}

/// How many tracks the file says its disc holds, if it says so at all.
fn announced_total(tags: &BTreeMap<String, Vec<String>>) -> Option<u32> {
    announced(tags, "tracktotal", "tracknumber")
}

/// How many discs the file says its set holds, if it says so at all.
fn announced_discs(tags: &BTreeMap<String, Vec<String>>) -> Option<u32> {
    announced(tags, "disctotal", "discnumber")
}

fn announced_tags<'a>(
    catalog: &'a Catalog,
    track: &model::Track,
) -> Option<&'a BTreeMap<String, Vec<String>>> {
    // Timed programmes share their source's declared totals. An ordinary image
    // member has its own tags and must not inherit its container's numbering.
    match catalog.image_entry(track) {
        Some(entry) if !entry.is_timed() => Some(&entry.tags.fields),
        _ => catalog.file(track.file_id).map(|file| &file.tags),
    }
}

/// One observation made on the library, tied to the files that carry it.
#[derive(Debug, Clone)]
pub struct Issue {
    /// What was observed, which also decides how serious the observation is.
    pub kind: IssueKind,
    /// Plain description, ready to be displayed.
    pub detail: String,
    /// Files concerned (a single one, or several for duplicates).
    pub files: Vec<String>,
    /// Catalogue entries the observation is about, so a reader can open them.
    pub subjects: Vec<(model::EntityKind, Id)>,
    /// The values inside `detail`, by a stable name, for a client that writes its own sentence.
    pub facts: BTreeMap<&'static str, String>,
    /// The source has no usual place for this information, so its absence is only a remark.
    routine: bool,
}

impl Issue {
    fn new(kind: IssueKind, detail: String, files: Vec<String>) -> Self {
        Self {
            kind,
            detail,
            files,
            subjects: Vec::new(),
            facts: BTreeMap::new(),
            routine: false,
        }
    }

    fn about(mut self, kind: model::EntityKind, id: Id) -> Self {
        self.subjects.push((kind, id));
        self
    }

    /// Point at the first track a file holds.
    fn about_file(self, catalog: &Catalog, file: Id) -> Self {
        match catalog.tracks.iter().find(|track| track.file_id == file) {
            Some(track) => self.about(model::EntityKind::Track, track.id),
            None => self,
        }
    }

    fn about_entity(self, catalog: &Catalog, entity: &crate::user::EntityRef) -> Self {
        match entity.resolve(catalog) {
            Some(id) => self.about(entity.kind, id),
            None => self,
        }
    }

    fn with(mut self, name: &'static str, value: impl ToString) -> Self {
        self.facts.insert(name, value.to_string());
        self
    }

    fn routine_when(mut self, routine: bool) -> Self {
        self.routine = routine;
        self
    }

    /// Weight of the observation: that of its kind, unless the source could not be expected to
    /// carry what is missing.
    pub fn severity(&self) -> Severity {
        if self.routine {
            Severity::Info
        } else {
            self.kind.severity()
        }
    }
}

/// Full analysis. The result is sorted by severity then by kind, for a display
/// that is stable from one run to the next.
pub fn diagnose(catalog: &Catalog, sources: &crate::sources::Sources) -> Vec<Issue> {
    let mut issues = Vec::new();
    check_tracks(catalog, &mut issues);
    check_integrity(catalog, &mut issues);
    check_imported_analyses(catalog, &mut issues);
    check_source_quality(catalog, sources, &mut issues);
    let edition_sources = sources.edition_sources(catalog);
    check_source_disagreements(catalog, sources, &edition_sources, &mut issues);
    check_sources(catalog, sources, &edition_sources, &mut issues);
    check_duplicate_albums(catalog, &mut issues);
    check_other_editions(catalog, &mut issues);
    check_duplicates(catalog, &mut issues);
    check_same_audio(catalog, &mut issues);
    check_releases(catalog, &mut issues);
    check_same_person(catalog, &mut issues);

    issues.sort_by(|a, b| {
        a.severity()
            .cmp(&b.severity())
            .then_with(|| a.kind.cmp(&b.kind))
            .then_with(|| a.files.cmp(&b.files))
    });
    issues
}

/// Personal relationship annotations whose edge is absent from the current graph.
///
/// They are kept rather than deleted: a disconnected drive, a rejected source
/// claim, or a later rescan can make the relationship visible again.
/// Account-specific callers must first scope the supplied relationship
/// annotations to their owner; this generic helper does not select one.
pub fn orphaned_relation_annotations(
    catalog: &Catalog,
    sources: &crate::sources::Sources,
    user: &crate::user::UserData,
) -> Vec<Issue> {
    let current = crate::graph::edges(catalog, sources)
        .into_iter()
        .map(|edge| edge.reference)
        .collect::<BTreeSet<_>>();
    user.relation_annotations
        .iter()
        .filter(|annotation| {
            !current.contains(&annotation.relation)
                && (!annotation.relation.kind.starts_with("credit:")
                    || !current.iter().any(|relation| {
                        crate::user::same_annotation_relation(catalog, &annotation.relation, relation)
                    }))
        })
        .map(|annotation| Issue::new(IssueKind::OrphanedRelationAnnotation, format!(
                "{} → {} → {} is not in the current graph; it is kept — aede relation {} --remove drops your annotation",
                annotation.relation.source.to_token(),
                annotation.relation.kind,
                annotation.relation.target.to_token(),
                annotation.relation.id()
            ), Vec::new()))
        .collect()
}

/// Number of problems per severity.
pub fn summary(issues: &[Issue]) -> BTreeMap<Severity, usize> {
    let mut out = BTreeMap::new();
    for issue in issues {
        *out.entry(issue.severity()).or_insert(0) += 1;
    }
    out
}

fn tagged_track_title<'a>(file: &'a model::AudioFile, track: &model::Track) -> Option<&'a str> {
    let Some(selection) = track.sacd else {
        return crate::tags::first_text_value(file.tags.get("title")?);
    };
    // The title tag on a SACD image describes the disc, not its selected track.
    file.sacd
        .as_ref()?
        .tracks
        .get(usize::from(selection.track))
        .filter(|entry| entry.selection == selection)?
        .title
        .as_deref()
        .and_then(crate::tags::nonblank_text)
}

/// A disc track whose title is not the numbered fallback was named by the listener.
fn named_by_hand(catalog: &Catalog, track: &model::Track) -> bool {
    let fallback = match (track.sacd, catalog.image_entry(track)) {
        (Some(_), _) => track.track_no.map(|number| format!("Track {number}")),
        (None, Some(entry)) => entry.display_title().map(Cow::into_owned),
        (None, None) => None,
    };
    crate::disc_names::accepts(catalog, track)
        && fallback.is_some_and(|fallback| fallback != track.title)
}

/// Discs and video files hold a performance rather than tagged songs: a chapter without a name is
/// how they are made, not something their owner forgot.
fn rarely_tagged(catalog: &Catalog, track: &model::Track, path: &str) -> bool {
    track.sacd.is_some()
        || catalog
            .image_entry(track)
            .is_some_and(|entry| entry.is_timed() && !entry.is_cue())
        || std::path::Path::new(path)
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| {
                ["mkv", "webm", "mp4", "m4v", "mov", "avi"]
                    .iter()
                    .any(|video| extension.eq_ignore_ascii_case(video))
            })
}

fn check_tracks(catalog: &Catalog, issues: &mut Vec<Issue>) {
    // Only disc tracks can owe their artist to an entered name rather than to a tag.
    let credited = std::cell::LazyCell::new(|| {
        catalog
            .credits
            .iter()
            .filter(|credit| {
                credit.entity_kind == model::EntityKind::Track && credit.role == "main"
            })
            .map(|credit| credit.entity_id)
            .collect::<BTreeSet<_>>()
    });
    for track in &catalog.tracks {
        let Some(file) = catalog.file_of_track(track) else {
            continue;
        };
        let path = file.path.clone();
        let untagged_source = rarely_tagged(catalog, track, &path);
        let cue = catalog
            .image_entry(track)
            .and_then(|entry| entry.cue.as_ref());
        // Tracks of one image share its path, so the sentence says which one is meant.
        let report = |kind, detail: String| {
            let detail = if let Some(selection) = track.sacd {
                format!(
                    "SACD track {} (area {}) — {detail}",
                    u16::from(selection.track) + 1,
                    u16::from(selection.area) + 1
                )
            } else if let Some(cue) = cue {
                format!("CUE {:?} track {} — {detail}", cue.sheet, cue.number)
            } else if let Some(member) = &track.image_member {
                format!("Image member {member:?} — {detail}")
            } else {
                detail
            };
            Issue::new(kind, detail, vec![path.clone()]).about(model::EntityKind::Track, track.id)
        };

        if tagged_track_title(&file, track).is_none() && !named_by_hand(catalog, track) {
            let detail = if track.sacd.is_some() {
                format!(
                    "no title in the SACD track table; shown as \"{}\"",
                    track.title
                )
            } else if cue.is_some() {
                format!(
                    "no track title in the CUE sheet; shown as \"{}\"",
                    track.title
                )
            } else if catalog
                .image_entry(track)
                .is_some_and(crate::data_image::Entry::is_timed)
            {
                format!(
                    "the disc does not name this chapter; shown as \"{}\"",
                    track.title
                )
            } else {
                format!("title inferred from the file name: \"{}\"", track.title)
            };
            issues.push(
                report(IssueKind::MissingTitle, detail)
                    .with("shown_as", &track.title)
                    .routine_when(untagged_source),
            );
        }
        if model::builder::credited(&file.tags, "artists", "artist").is_empty()
            && !(crate::disc_names::accepts(catalog, track) && credited.contains(&track.id))
        {
            issues.push(
                report(
                    IssueKind::MissingArtist,
                    "no usable artist in the tags".into(),
                )
                .routine_when(untagged_source),
            );
        }
        if track.release_id.is_none() {
            issues.push(
                report(
                    IssueKind::MissingAlbum,
                    "track cannot be attached to an album".into(),
                )
                .routine_when(untagged_source),
            );
        }
        if track.duration_ms.is_none() {
            issues.push(report(
                IssueKind::MissingDuration,
                "duration not determined: file possibly corrupted".into(),
            ));
        }
        if track.release_id.is_some() && track.track_no.is_none() {
            issues.push(report(
                IssueKind::MissingTrackNumber,
                "playback order not guaranteed within the album".into(),
            ));
        }

        let year = catalog.track_date(track).and_then(|(_, year)| year);
        match year {
            None => issues.push(report(IssueKind::MissingDate, "no usable year".into())),
            Some(year) if !(1860..=2100).contains(&year) => issues.push(
                report(IssueKind::SuspiciousYear, format!("year announced: {year}"))
                    .with("year", year),
            ),
            Some(_) => {}
        }
    }
}

/// Reports the files whose stored checksums did not match.
///
/// Only what `aede check` has already established: this never reads a file, so
/// `doctor` stays instant. Files with no verdict are silently passed over here
/// and counted by the command itself, which can say how to obtain one.
fn check_integrity(catalog: &Catalog, issues: &mut Vec<Issue>) {
    for file in &catalog.files {
        if let Some(record) = &file.integrity
            && let crate::audit::integrity::Verdict::Damaged { detail } = &record.verdict
        {
            issues.push(
                Issue::new(
                    IssueKind::DamagedAudio,
                    format!("{detail} — restore from a backup or rip again"),
                    vec![file.path.clone()],
                )
                .about_file(catalog, file.id),
            );
        }
    }
}

/// Where a source and the tags say different things about one release.
///
/// Only releases for now, and on purpose: an artist's country has no tag to
/// disagree with, so a fetched artist fact is an addition rather than a second
/// opinion. A release is where the two actually meet — Picard writes
/// `RELEASETYPE`, `DATE` and `LABEL` — and it is therefore the only place this
/// report has anything to say.
///
/// A record the catalog cannot place is skipped rather than reported, exactly
/// as a waiting analysis is: it is not a defect that MusicBrainz holds
/// something about an album nobody has scanned yet.
fn check_source_quality(
    catalog: &Catalog,
    sources: &crate::sources::Sources,
    issues: &mut Vec<Issue>,
) {
    use crate::sources::{Facts, ReviewReason};

    for item in sources
        .review_items(catalog)
        .into_iter()
        .filter(|item| item.decision.is_none())
    {
        let (kind, detail) = match item.reason {
            ReviewReason::Approximate { score } => (
                IssueKind::SourceNeedsReview,
                format!(
                    "{} {}: {} proposed {} at {score}% — aede review --accept={} or --reject={}",
                    item.entity.kind.as_str(),
                    item.entity.key,
                    item.source,
                    item.source_id
                        .as_deref()
                        .unwrap_or("an unidentified candidate"),
                    item.id,
                    item.id
                ),
            ),
            ReviewReason::IdentityConflict {
                local_id,
                sourced_id,
            } => (
                IssueKind::SourceIdentityConflict,
                format!(
                    "{} {}: local identity {local_id}, {} says {sourced_id} — \
                     aede review --accept={} or --reject={}",
                    item.entity.kind.as_str(),
                    item.entity.key,
                    item.source,
                    item.id,
                    item.id
                ),
            ),
            ReviewReason::PriorDecision => continue,
        };
        issues.push(
            Issue::new(kind, detail, files_for_entity(catalog, &item.entity))
                .about_entity(catalog, &item.entity)
                .with("source", &item.source),
        );
    }

    // A trusted recording may still carry only identification facts. That is
    // not an ambiguous identity any more, but it does mean the graph cannot
    // claim its credits are complete. Another placement can already carry a
    // trusted completed answer for this same canonical recording.
    let complete_recordings: BTreeSet<_> = crate::credit_coverage::recordings(catalog, sources)
        .into_iter()
        .filter(|coverage| {
            matches!(
                coverage.status,
                crate::credit_coverage::CreditStatus::Empty
                    | crate::credit_coverage::CreditStatus::Credited
            )
        })
        .map(|coverage| coverage.recording_id)
        .collect();
    let mut reported_recordings = BTreeSet::new();
    let mut incomplete_files = BTreeSet::new();
    for record in &sources.records {
        let Facts::Track(facts) = &record.facts else {
            continue;
        };
        if !sources.is_trusted(catalog, record)
            || facts.recording.is_none()
            || facts.relationships_complete
        {
            continue;
        }
        let entity = record.entity();
        let Some(track) = entity.resolve(catalog).and_then(|id| catalog.track(id)) else {
            continue;
        };
        if complete_recordings.contains(&track.recording_id) {
            continue;
        }
        reported_recordings.insert(track.recording_id);
        if let Some(file) = catalog.file(track.file_id) {
            incomplete_files.insert(&file.path);
        }
    }
    if !reported_recordings.is_empty() {
        issues.push(Issue::new(IssueKind::IncompleteSourceCredits, format!(
                "{} identified without a complete relationship pass — run aede credits to inspect lookup status",
                match reported_recordings.len() {
                    1 => "1 recording is".to_string(),
                    count => format!("{count} recordings are"),
                }
            ), incomplete_files.into_iter().cloned().collect()).with("recordings", reported_recordings.len()));
    }
}

fn files_for_entity(catalog: &Catalog, entity: &crate::user::EntityRef) -> Vec<String> {
    let Some(id) = entity.resolve(catalog) else {
        return Vec::new();
    };
    let track_ids: Vec<Id> = match entity.kind {
        model::EntityKind::Track => vec![id],
        model::EntityKind::Release => catalog
            .release(id)
            .map(|release| release.track_ids.clone())
            .unwrap_or_default(),
        model::EntityKind::Artist => catalog.tracks_of_artist(id),
        model::EntityKind::Label => catalog.tracks_of_label(id),
        _ => Vec::new(),
    };
    track_ids
        .into_iter()
        .filter_map(|track| catalog.track(track))
        .filter_map(|track| catalog.file(track.file_id))
        .map(|file| file.path.clone())
        .take(1)
        .collect()
}

fn check_source_disagreements(
    catalog: &Catalog,
    sources: &crate::sources::Sources,
    edition_sources: &EditionSources<'_>,
    issues: &mut Vec<Issue>,
) {
    use crate::sources::Facts;
    use crate::user::{EntityRef, ReferenceIndex};

    let mut by_entity = BTreeMap::<_, Vec<_>>::new();
    for (id, record) in edition_sources.iter() {
        if sources.is_trusted(catalog, record)
            && let Some(entity) = EntityRef::of(catalog, model::EntityKind::Release, id)
        {
            by_entity.entry(entity).or_default().push(record);
        }
    }

    let mut release_references = None;
    for record in &sources.records {
        let mut entity = record.entity();
        if entity.kind == model::EntityKind::Release {
            let references = release_references.get_or_insert_with(|| {
                ReferenceIndex::new(catalog, BTreeSet::from([model::EntityKind::Release]))
            });
            // Resolved editions already use the selected provider snapshots.
            // Detached answers still disagree on their original reference.
            if references.resolve(&entity).is_some() {
                continue;
            }
        }
        if !sources.is_trusted(catalog, record) {
            continue;
        }
        // A provider can retain the MBID spelling for an artist already filed by name.
        if entity.kind == model::EntityKind::Artist
            && entity.key.starts_with("mbid:")
            && let Some(local) = entity
                .resolve(catalog)
                .and_then(|id| EntityRef::of(catalog, entity.kind, id))
        {
            entity = local;
        }
        by_entity.entry(entity).or_default().push(record);
    }
    for (entity, records) in by_entity {
        if records.len() < 2 {
            continue;
        }
        for left_index in 0..records.len() {
            for right in records.iter().skip(left_index + 1) {
                let left = records[left_index];
                if left.source == right.source {
                    continue;
                }
                for (field, a, b) in conflicting_fields(&left.facts, &right.facts) {
                    issues.push(
                        Issue::new(
                            IssueKind::SourcesDisagree,
                            format!(
                                "{} {}: {} says {field} is \"{a}\", {} says \"{b}\"",
                                entity.kind.as_str(),
                                entity.key,
                                left.source,
                                right.source
                            ),
                            files_for_entity(catalog, &entity),
                        )
                        .about_entity(catalog, &entity)
                        .with("field", field)
                        .with("source", &left.source)
                        .with("value", &a)
                        .with("other_source", &right.source)
                        .with("other_value", &b),
                    );
                }
            }
        }
    }

    fn conflicting_fields(left: &Facts, right: &Facts) -> Vec<(&'static str, String, String)> {
        use crate::sources::{Verdict, verdict, verdict_date};

        let mut out = Vec::new();
        let mut compare = |field: &'static str,
                           a: Option<&str>,
                           b: Option<&str>,
                           verdict: fn(&str, Option<&str>) -> Verdict| {
            if let (Some(a), Some(b)) = (a, b)
                && matches!(verdict(a, Some(b)), Verdict::Differs { .. })
            {
                out.push((field, a.to_string(), b.to_string()));
            }
        };
        match (left, right) {
            (Facts::Artist(a), Facts::Artist(b)) => {
                compare("type", a.kind.as_deref(), b.kind.as_deref(), verdict);
                compare("area", a.area.as_deref(), b.area.as_deref(), verdict);
                compare(
                    "begin date",
                    a.began.as_deref(),
                    b.began.as_deref(),
                    verdict_date,
                );
                compare(
                    "end date",
                    a.ended.as_deref(),
                    b.ended.as_deref(),
                    verdict_date,
                );
            }
            (Facts::Release(a), Facts::Release(b)) => {
                compare(
                    "release type",
                    a.primary_type.as_deref(),
                    b.primary_type.as_deref(),
                    verdict,
                );
                compare(
                    "first release date",
                    a.first_released.as_deref(),
                    b.first_released.as_deref(),
                    verdict_date,
                );
                compare("label", a.label.as_deref(), b.label.as_deref(), verdict);
            }
            (Facts::Track(a), Facts::Track(b)) => {
                compare("title", a.title.as_deref(), b.title.as_deref(), verdict);
                compare("album", a.album.as_deref(), b.album.as_deref(), verdict);
                if let (Some(a), Some(b)) = (a.recording.as_deref(), b.recording.as_deref())
                    && !a.trim().is_empty()
                    && !b.trim().is_empty()
                    && !crate::musicbrainz::same_id(a, b)
                {
                    out.push(("recording", a.to_string(), b.to_string()));
                }
                if let Verdict::Differs { theirs, yours } =
                    crate::sources::verdict_artist_credits(&a.artists, &b.artists)
                {
                    out.push(("artists", theirs, yours));
                }
            }
            _ => {}
        }
        out
    }
}

fn check_sources(
    catalog: &Catalog,
    sources: &crate::sources::Sources,
    edition_sources: &EditionSources<'_>,
    issues: &mut Vec<Issue>,
) {
    use crate::sources::{self, Facts, Verdict};

    for (id, record) in edition_sources.iter() {
        let (Some(release), Facts::Release(facts)) = (catalog.release(id), &record.facts) else {
            continue;
        };
        if !sources.is_trusted(catalog, record) {
            continue;
        }

        let comparisons = [
            (
                "release type",
                facts
                    .primary_type
                    .as_deref()
                    .map(|value| sources::verdict_release_type(catalog, release, value)),
            ),
            (
                "date",
                facts
                    .first_released
                    .as_deref()
                    .map(|value| (sources::verdict_date(value, release.date.as_deref()), None)),
            ),
            (
                "label",
                facts.label.as_deref().map(|value| {
                    (
                        sources::verdict_release_label(catalog, release, value),
                        None,
                    )
                }),
            ),
        ];

        for (what, comparison) in comparisons {
            let Some((Verdict::Differs { theirs, yours }, tag_path)) = comparison else {
                continue;
            };
            let path = tag_path.or_else(|| {
                release
                    .track_ids
                    .iter()
                    .filter_map(|&id| catalog.track(id))
                    .filter(|track| {
                        what != "date"
                            || catalog
                                .track_date(track)
                                .is_some_and(|(date, _)| date.trim() == yours.as_str())
                    })
                    .find_map(|track| catalog.file(track.file_id))
                    .map(|file| file.path.as_str())
            });
            issues.push(
                Issue::new(
                    IssueKind::SourceDisagrees,
                    format!(
                        "\"{}\": {} says the {what} is \"{theirs}\", the tags say \"{yours}\"",
                        release.title, record.source
                    ),
                    path.into_iter().map(str::to_owned).collect(),
                )
                .about(model::EntityKind::Release, id)
                .with("field", what)
                .with("source", &record.source)
                .with("value", &theirs)
                .with("local_value", &yours),
            );
        }
    }
}

/// Report retained MD5 mismatches against the separate STREAMINFO signature.
fn check_imported_analyses(catalog: &Catalog, issues: &mut Vec<Issue>) {
    use crate::audit::integrity::{FLAC_METHOD, Verdict};

    let files: BTreeMap<&str, &model::AudioFile> =
        catalog.files.iter().map(|f| (f.path.as_str(), f)).collect();
    for (file, record, current) in crate::analysis::latest_file_analyses(&catalog.analyses, &files)
    {
        // An analysis of bytes that changed since says nothing about the file
        // that is there now.
        if !current {
            continue;
        }

        if record.md5_failed() {
            let mut detail = format!(
                "{} found the audio does not match the file's own MD5",
                record.source
            );
            if file.integrity.as_ref().is_some_and(|result| {
                result.method == FLAC_METHOD && result.verdict == Verdict::Intact
            }) {
                detail.push_str(". FLAC frame checksums passed.");
            }
            issues.push(
                Issue::new(IssueKind::Md5Mismatch, detail, vec![file.path.clone()])
                    .about_file(catalog, file.id),
            );
        }

        // The spectral verdicts — transcoding, upscaling, upsampling — are read
        // from the report, stored and kept up to date, and deliberately not
        // reported here. See `analysis::FileAnalysis::suspect_encoding`, which
        // nothing calls on purpose.
    }
}

/// Reports the albums the model linked to a copy of themselves.
///
/// Only the copies that are identical in quality: a hi-res edition beside the
/// CD rip is a deliberate second copy and not something to fix.
fn check_duplicate_albums(catalog: &Catalog, issues: &mut Vec<Issue>) {
    let mut seen: std::collections::BTreeSet<(Id, Id)> = Default::default();
    let mut sizes = None;
    for relation in &catalog.relations {
        if relation.kind == model::DUPLICATE
            && let Some(pair) = release_pair(relation)
        {
            let Some(release) = catalog.release(relation.source_id) else {
                continue;
            };
            let other_id = relation.target_id;
            if !seen.insert(pair) {
                continue;
            }
            let Some(other) = catalog.release(other_id) else {
                continue;
            };
            // The smaller of the two is what deleting one would free; both are
            // named, since only the user knows which folder to keep.
            let sizes = sizes.get_or_insert_with(|| exclusive_release_sizes(catalog));
            let wasted = sizes
                .get(&release.id)
                .copied()
                .unwrap_or(0)
                .min(sizes.get(&other_id).copied().unwrap_or(0));
            issues.push(
                Issue::new(
                    IssueKind::DuplicateAlbum,
                    format!(
                        "\"{}\" is present twice in the same quality ({} recoverable)",
                        release.title,
                        text::format_size(wasted)
                    ),
                    vec![release.folder.clone(), other.folder.clone()],
                )
                .about(model::EntityKind::Release, release.id)
                .about(model::EntityKind::Release, other_id)
                .with("bytes", wasted),
            );
        }
    }
}

fn release_pair(relation: &model::Relation) -> Option<(Id, Id)> {
    let (left, right) = (relation.source_id, relation.target_id);
    (relation.source_kind == model::EntityKind::Release
        && relation.target_kind == model::EntityKind::Release
        && left != right)
        .then_some((left.min(right), left.max(right)))
}

/// True when the album diagnostics already cover every pair of occurrences.
///
/// A copied album would otherwise be reported once per track, and so would a
/// hi-res edition sitting beside its CD rip — which is not a defect at all. The
/// album-level lines say both things once, and name the folders.
fn covered_by_the_album(
    catalog: &Catalog,
    linked: &BTreeSet<(Id, Id)>,
    cluster: &[(Id, u64)],
) -> bool {
    let releases: BTreeSet<Id> = cluster
        .iter()
        .filter_map(|&(id, _)| catalog.track(id))
        .filter_map(|t| t.release_id)
        .collect();
    if releases.len() != cluster.len() || releases.len() < 2 {
        return false;
    }
    // Two editions can each agree with an incomplete third edition without
    // agreeing with one another. Keep the track diagnosis for an uncovered pair.
    let mut remaining = releases.iter().copied();
    while let Some(left) = remaining.next() {
        if !remaining
            .clone()
            .all(|right| linked.contains(&(left, right)))
        {
            return false;
        }
    }
    true
}

/// Notes the albums kept in two encodings. Not a defect: a hi-res copy beside
/// the CD rip is a choice, and saying nothing at all would look like an
/// oversight next to the duplicate lines.
fn check_other_editions(catalog: &Catalog, issues: &mut Vec<Issue>) {
    let mut seen: std::collections::BTreeSet<(Id, Id)> = Default::default();
    for relation in &catalog.relations {
        if relation.kind == model::OTHER_EDITION
            && let Some(pair) = release_pair(relation)
        {
            let Some(release) = catalog.release(relation.source_id) else {
                continue;
            };
            let other_id = relation.target_id;
            if !seen.insert(pair) {
                continue;
            }
            let Some(other) = catalog.release(other_id) else {
                continue;
            };
            issues.push(
                Issue::new(
                    IssueKind::OtherEdition,
                    format!(
                        "\"{}\" is kept in two encodings ({} and {})",
                        release.title,
                        quality_summary(catalog, release.id),
                        quality_summary(catalog, other_id)
                    ),
                    vec![release.folder.clone(), other.folder.clone()],
                )
                .about(model::EntityKind::Release, release.id)
                .about(model::EntityKind::Release, other_id)
                .with("quality", quality_summary(catalog, release.id))
                .with("other_quality", quality_summary(catalog, other_id)),
            );
        }
    }
}

/// The formats a release is made of, in one short phrase.
fn quality_summary(catalog: &Catalog, release_id: Id) -> String {
    let labels: std::collections::BTreeSet<String> = catalog
        .release(release_id)
        .map(|r| {
            r.track_ids
                .iter()
                .filter_map(|&id| catalog.track(id))
                .filter_map(|t| catalog.file_of_track(t))
                .map(|f| f.properties.quality_label())
                .collect()
        })
        .unwrap_or_default();
    labels.into_iter().collect::<Vec<_>>().join(", ")
}

fn exclusive_release_sizes(catalog: &Catalog) -> BTreeMap<Id, u64> {
    let mut whole_files = BTreeMap::new();
    for track in &catalog.tracks {
        // A shared file cannot be recovered by removing just one edition.
        // Image members do not establish that their container can be removed.
        let release = track
            .release_id
            .filter(|_| track.image_member.is_none() && track.sacd.is_none());
        whole_files
            .entry(track.file_id)
            .and_modify(|previous| {
                if *previous != release {
                    *previous = None;
                }
            })
            .or_insert(release);
    }
    let mut sizes = BTreeMap::<Id, u64>::new();
    for (file_id, release) in whole_files {
        if let Some(release) = release
            && let Some(file) = catalog.file(file_id)
        {
            let total = sizes.entry(release).or_default();
            *total = total.saturating_add(file.size);
        }
    }
    sizes
}

/// Identical retained acoustic fingerprints, shared by diagnosis and the dedicated duplicate report.
/// Fingerprint equality is perceptual evidence; it does not certify exact source PCM.
pub fn acoustic_groups(catalog: &Catalog) -> BTreeMap<&str, Vec<&crate::model::AudioFile>> {
    let mut groups: BTreeMap<&str, Vec<&crate::model::AudioFile>> = BTreeMap::new();
    let usable = catalog.files.iter().filter_map(|file| {
        let print = file.fingerprint.as_ref()?;
        let data = print.data.trim();
        (print.seconds > 0 && !data.is_empty()).then_some((data, file))
    });
    for (data, file) in usable {
        groups.entry(data).or_default().push(file);
    }
    groups.retain(|_, files| files.len() > 1);
    groups
}
fn check_same_audio(catalog: &Catalog, issues: &mut Vec<Issue>) {
    for files in acoustic_groups(catalog).into_values() {
        issues.push(Issue::new(IssueKind::SameAudio, format!(
                "{} files share an acoustic fingerprint. Confirm file or PCM equality before removing a copy.",
                files.len()
            ), files.iter().map(|f| f.path.clone()).collect()).with("files", files.len()));
    }
}

fn distinct_track_paths<'a>(
    catalog: &Catalog,
    tracks: impl Iterator<Item = &'a model::Track>,
) -> Vec<String> {
    let mut files = BTreeSet::new();
    tracks
        .filter(|track| files.insert(track.file_id))
        .filter_map(|track| catalog.file(track.file_id))
        .map(|file| file.path.clone())
        .collect()
}

/// Suggests copies with matching tagged artist/title and readable durations.
///
/// Filename-derived titles are not identity evidence. A group spans at most
/// three seconds, so intermediate durations cannot join different versions.
fn check_duplicates(catalog: &Catalog, issues: &mut Vec<Issue>) {
    let mut groups = BTreeMap::<_, Vec<_>>::new();

    for track in &catalog.tracks {
        let Some(file) = catalog.file_of_track(track) else {
            continue;
        };
        let Some(duration) = track.duration_ms.filter(|duration| *duration > 0) else {
            continue;
        };
        let Some(title) = tagged_track_title(&file, track).and_then(text::SearchText::new) else {
            continue;
        };
        let mut artists: Vec<_> = model::builder::credited(&file.tags, "artists", "artist")
            .into_iter()
            .filter_map(|name| text::SearchText::new(&name).map(|name| name.needle().to_owned()))
            .collect();
        if artists.is_empty() {
            continue;
        }
        artists.sort_unstable();
        artists.dedup();
        groups
            .entry((artists, title.needle().to_owned()))
            .or_default()
            .push((track.id, duration));
    }

    // A studio album and a compilation can share dozens of recordings. That is
    // one fact about two releases, so the tracks are gathered by the set of
    // releases they appear on.
    let mut shared = BTreeMap::<BTreeSet<Id>, Vec<Vec<Id>>>::new();
    let mut names = BTreeMap::<Id, String>::new();
    let linked_albums: BTreeSet<_> = catalog
        .relations
        .iter()
        .filter(|relation| {
            matches!(
                relation.kind.as_str(),
                model::DUPLICATE | model::OTHER_EDITION
            )
        })
        .filter_map(release_pair)
        .collect();
    for ((artists, title), entries) in groups {
        if entries.len() < 2 {
            continue;
        }
        for cluster in duplicate_clusters(catalog, entries)
            .into_iter()
            .filter(|cluster| cluster.len() > 1)
        {
            // A copied album would otherwise be reported once per track: the
            // album-level issue already names the two folders, and thirteen
            // lines saying the same thing bury everything else.
            if covered_by_the_album(catalog, &linked_albums, &cluster) {
                continue;
            }
            let ids: Vec<Id> = cluster.iter().map(|&(id, _)| id).collect();
            let releases: Option<BTreeSet<Id>> = ids
                .iter()
                .map(|&id| catalog.track(id).and_then(|track| track.release_id))
                .collect();
            names.insert(ids[0], format!("\"{title}\" by \"{}\"", artists.join(", ")));
            match releases.filter(|releases| releases.len() > 1) {
                Some(releases) => shared.entry(releases).or_default().push(ids),
                None => issues.push(repeated_track(catalog, &names[&ids[0]], &ids)),
            }
        }
    }
    for (releases, clusters) in shared {
        let issue = match clusters.as_slice() {
            [only] => repeated_track(catalog, &names[&only[0]], only),
            several => {
                let titles: Vec<_> = releases
                    .iter()
                    .filter_map(|&id| catalog.release(id))
                    .map(|release| format!("\"{}\"", release.title))
                    .collect();
                let wasted = several
                    .iter()
                    .map(|ids| {
                        recoverable_track_bytes(
                            catalog,
                            ids.iter().filter_map(|&id| catalog.track(id)),
                        )
                    })
                    .fold(0u64, u64::saturating_add);
                Issue::new(
                    IssueKind::DuplicateTrack,
                    format!(
                        "{} tracks present on each of {} ({} recoverable)",
                        several.len(),
                        titles.join(", "),
                        text::format_size(wasted)
                    ),
                    distinct_track_paths(
                        catalog,
                        several.iter().flatten().filter_map(|&id| catalog.track(id)),
                    ),
                )
                .with("tracks", several.len())
            }
        };
        issues.push(releases.into_iter().fold(issue, |issue, id| {
            issue.about(model::EntityKind::Release, id)
        }));
    }
}

/// One recording found several times, described by its own name.
fn repeated_track(catalog: &Catalog, name: &str, ids: &[Id]) -> Issue {
    let tracks = || ids.iter().filter_map(|&id| catalog.track(id));
    let issue = Issue::new(
        IssueKind::DuplicateTrack,
        format!(
            "{name} present {} times ({} recoverable)",
            ids.len(),
            text::format_size(recoverable_track_bytes(catalog, tracks()))
        ),
        distinct_track_paths(catalog, tracks()),
    )
    .with("tracks", 1);
    match tracks().next() {
        Some(track) => issue.with("title", &track.title),
        None => issue,
    }
}

fn duplicate_clusters(catalog: &Catalog, entries: Vec<(Id, u64)>) -> Vec<Vec<(Id, u64)>> {
    let recording = |track: Id| {
        catalog
            .track(track)
            .and_then(|track| catalog.recording_uuid(track.recording_id))
            .map(crate::musicbrainz::id_key)
    };
    let mut known = entries.iter().filter_map(|&(id, _)| recording(id));
    let conflicting = known
        .next()
        .is_some_and(|first| known.any(|id| id != first));
    let partitions = if conflicting {
        // An unidentified track cannot bridge two explicitly distinct recordings.
        let mut by_recording = BTreeMap::<_, Vec<_>>::new();
        for entry in entries {
            by_recording
                .entry(recording(entry.0))
                .or_default()
                .push(entry);
        }
        by_recording.into_values().collect()
    } else {
        vec![entries]
    };

    let mut clusters = Vec::new();
    for mut entries in partitions {
        entries.sort_by_key(|&(_, duration)| duration);
        let mut cluster = Vec::new();
        for entry in entries {
            // Compare with the shortest duration to avoid chains of different takes.
            if cluster
                .first()
                .is_some_and(|&(_, shortest)| entry.1.abs_diff(shortest) > 3_000)
            {
                clusters.push(std::mem::take(&mut cluster));
            }
            cluster.push(entry);
        }
        clusters.push(cluster);
    }
    clusters
}

fn recoverable_track_bytes<'a>(
    catalog: &Catalog,
    tracks: impl Iterator<Item = &'a model::Track>,
) -> u64 {
    let mut seen = BTreeSet::new();
    let whole_files = tracks
        .filter(|track| track.image_member.is_none() && track.sacd.is_none())
        .filter(|track| seen.insert(track.file_id))
        .filter_map(|track| catalog.file(track.file_id));
    let mut largest = 0;
    let mut recoverable = 0u64;
    for file in whole_files {
        // Keep the largest complete copy for a conservative estimate. Summing
        // only the other copies also preserves saturation for very large sets.
        recoverable = recoverable.saturating_add(largest.min(file.size));
        largest = largest.max(file.size);
    }
    recoverable
}

/// Fallback for folders that lack explicit edition evidence.
fn album_key(release: &model::Release) -> Option<(String, Id)> {
    let artist = release.album_artist_id?;
    let title = if release.key.is_empty() {
        text::SearchText::new(&release.title)?.into_key()
    } else {
        release.key.clone()
    };
    Some((title, artist))
}

fn edition_key(release: &model::Release) -> Option<Cow<'_, str>> {
    release
        .mbid
        .as_deref()
        .map(str::trim)
        .filter(|id| crate::musicbrainz::valid_id(id))
        .map(crate::musicbrainz::id_key)
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct DiscEvidence<'a> {
    group: Option<Cow<'a, str>>,
    identified_edition: bool,
    year: Option<u32>,
}

type AlbumDiscs<'a> = BTreeMap<u32, BTreeSet<DiscEvidence<'a>>>;

#[derive(Default)]
struct DiscIndex<'a> {
    albums: BTreeMap<(String, Id), AlbumDiscs<'a>>,
    editions: BTreeMap<Cow<'a, str>, BTreeSet<u32>>,
}

/// Index the explicit edition and the fallback metadata independently.
fn discs_by_album(catalog: &Catalog) -> DiscIndex<'_> {
    let mut out = DiscIndex::default();
    for release in &catalog.releases {
        let edition = edition_key(release);
        let discs: BTreeSet<_> = release
            .track_ids
            .iter()
            .filter_map(|&id| catalog.track(id))
            .map(|track| track.disc_no.unwrap_or(1).max(1))
            .collect();
        let evidence = DiscEvidence {
            group: catalog
                .valid_release_group_mbid(release)
                .map(crate::musicbrainz::id_key),
            identified_edition: edition.is_some(),
            year: release.year.filter(|&year| year > 0),
        };
        if let Some(edition) = edition {
            out.editions.entry(edition).or_default().extend(&discs);
        }
        if let Some(key) = album_key(release) {
            let album = out.albums.entry(key).or_default();
            for disc in discs {
                album.entry(disc).or_default().insert(evidence.clone());
            }
        }
    }
    out
}

#[derive(Default)]
struct DiscTracks<'a> {
    members: Vec<&'a model::Track>,
    numbered: Vec<u32>,
    unnumbered: usize,
    announced: u32,
}

/// Up to twelve positions, with an ellipsis when the caller found more.
fn listed(positions: &[u32]) -> String {
    let shown: Vec<_> = positions.iter().take(12).map(u32::to_string).collect();
    let rest = if positions.len() > 12 { "…" } else { "" };
    format!("{}{rest}", shown.join(", "))
}

fn check_releases(catalog: &Catalog, issues: &mut Vec<Issue>) {
    let discs_elsewhere = discs_by_album(catalog);
    for release in &catalog.releases {
        let tracks: Vec<_> = release
            .track_ids
            .iter()
            .filter_map(|&id| catalog.track(id))
            .collect();
        if tracks.is_empty() {
            continue;
        }
        let album_paths = || distinct_track_paths(catalog, tracks.iter().copied());

        // Gaps in the numbering, disc by disc — and what the files themselves
        // say the disc should hold, which is the only way to see the tracks
        // missing from the *end*. On gaps alone, an album truncated after track
        // 9 of 12 looks perfectly whole: there is nothing between 1 and 9 left
        // to be missing. That is exactly the shape an interrupted rip has, so
        // the check was blind to its most common case.
        let mut by_disc = BTreeMap::<u32, DiscTracks<'_>>::new();
        for &track in &tracks {
            let entry = by_disc
                .entry(track.disc_no.unwrap_or(1).max(1))
                .or_default();
            entry.members.push(track);
            match track.track_no {
                Some(0) => (),
                Some(no) => entry.numbered.push(no),
                None => entry.unnumbered += 1,
            }
            if let Some(total) = announced_tags(catalog, track).and_then(announced_total) {
                entry.announced = entry.announced.max(total);
            }
        }
        for (disc, mut tracks) in by_disc {
            tracks.numbered.sort_unstable();
            tracks.numbered.dedup();
            // A total smaller than what is present is a wrong tag, not a
            // missing track, so the ceiling is whichever of the two is larger.
            let max = tracks
                .numbered
                .last()
                .copied()
                .unwrap_or(0)
                .max(tracks.announced);
            if tracks.unnumbered > 0 {
                // Any unnumbered track could occupy one of the missing positions.
                let present = tracks.numbered.len() + tracks.unnumbered;
                let missing = u64::from(max).saturating_sub(present as u64);
                if missing > 0 {
                    issues.push(Issue::new(IssueKind::IncompleteAlbum, format!(
                            "\"{}\" disc {disc}: at least {missing} missing {} ({} without a track number)",
                            release.title,
                            if missing == 1 { "track" } else { "tracks" },
                            tracks.unnumbered
                        ), distinct_track_paths(catalog, tracks.members.iter().copied())).about(model::EntityKind::Release, release.id).with("disc", disc).with("missing_count", missing));
                }
                continue;
            }
            // Only twelve positions and an ellipsis are displayed. Totals
            // come from untrusted tags and must not allocate billions of rows.
            let missing: Vec<u32> = (1..=max)
                .filter(|n| tracks.numbered.binary_search(n).is_err())
                .take(13)
                .collect();
            if !missing.is_empty() {
                issues.push(
                    Issue::new(
                        IssueKind::IncompleteAlbum,
                        format!(
                            "\"{}\" disc {disc}: missing tracks {}",
                            release.title,
                            listed(&missing)
                        ),
                        distinct_track_paths(catalog, tracks.members.iter().copied()),
                    )
                    .about(model::EntityKind::Release, release.id)
                    .with("disc", disc)
                    .with("missing_tracks", listed(&missing)),
                );
            }
        }

        // A whole disc missing, which the check above cannot see: every disc
        // that is there is complete, and nothing in the numbering says how many
        // there should be. A four-disc soundtrack ripped as three looks perfect
        // until the day it is played. `disctotal` answers it, and so does a
        // hole in the disc numbers themselves.
        let present: BTreeSet<u32> = tracks
            .iter()
            .map(|t| t.disc_no.unwrap_or(1).max(1))
            .collect();
        let highest_present = present.last().copied().unwrap_or(1);
        let announced = tracks
            .iter()
            .filter_map(|track| announced_tags(catalog, track))
            .filter_map(announced_discs)
            .max()
            .filter(|&total| total >= highest_present);
        // Same rule as the tracks: a total smaller than what is here is a wrong
        // tag rather than a missing disc.
        let ceiling = announced.unwrap_or(highest_present);
        let edition = edition_key(release);
        let same_edition = edition
            .as_deref()
            .and_then(|id| discs_elsewhere.editions.get(id));
        let group = catalog
            .valid_release_group_mbid(release)
            .map(crate::musicbrainz::id_key);
        let same_album = album_key(release).and_then(|key| discs_elsewhere.albums.get(&key));
        let year = release.year.filter(|&year| year > 0);
        let missing: Vec<u32> = (1..=ceiling)
            .filter(|n| !present.contains(n))
            // Not missing, merely somewhere else: a set laid out as two folders
            // the disc-folder rule does not recognise — "Album CD1" beside
            // "Album CD2" rather than under a common parent — makes two
            // releases, each of which would otherwise report the other as
            // missing. Look for it in the library before calling it lost.
            .filter(|n| !same_edition.is_some_and(|discs| discs.contains(n)))
            .filter(|n| {
                !same_album
                    .and_then(|discs| discs.get(n))
                    .is_some_and(|evidence| {
                        evidence.iter().any(|disc| {
                            (edition.is_none() || !disc.identified_edition)
                                && (group.is_none() || disc.group.is_none() || disc.group == group)
                                && !matches!((year, disc.year), (Some(year), Some(other)) if year != other)
                        })
                    })
            })
            .take(13)
            .collect();
        if !missing.is_empty() {
            let issue = Issue::new(
                IssueKind::IncompleteAlbum,
                format!(
                    "\"{}\": missing {} {}{}",
                    release.title,
                    if missing.len() > 1 { "discs" } else { "disc" },
                    listed(&missing),
                    match announced {
                        Some(total) => format!(" of {total}"),
                        None => String::new(),
                    }
                ),
                album_paths(),
            )
            .about(model::EntityKind::Release, release.id)
            .with("missing_discs", listed(&missing));
            issues.push(match announced {
                Some(total) => issue.with("announced_discs", total),
                None => issue,
            });
        }

        // A mix of codecs or sample rates within a single album: the sign of an
        // album pieced together from different sources.
        let properties: Vec<_> = tracks
            .iter()
            .filter_map(|track| catalog.track_properties(track))
            .collect();
        let codecs: BTreeSet<_> = properties
            .iter()
            .filter(|properties| properties.known_losslessness().is_some())
            .map(|properties| properties.codec.trim().to_ascii_lowercase())
            .collect();
        let rates: BTreeSet<_> = properties
            .iter()
            .filter_map(|properties| properties.sample_rate)
            .filter(|&rate| rate > 0)
            .collect();
        if codecs.len() > 1 || rates.len() > 1 {
            let (codec_count, rate_count) = (codecs.len(), rates.len());
            let codec_names = codecs.into_iter().collect::<Vec<_>>().join(", ");
            let rate_names = rates
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            let mut details = Vec::new();
            if codec_count > 1 {
                details.push(format!("codecs: {codec_names}"));
            }
            if rate_count > 1 {
                details.push(format!("sample rates: {rate_names}"));
            }
            issues.push(
                Issue::new(
                    IssueKind::MixedQuality,
                    format!("\"{}\" — {}", release.title, details.join("; ")),
                    album_paths(),
                )
                .about(model::EntityKind::Release, release.id)
                .with("codecs", codec_names)
                .with("sample_rates", rate_names),
            );
        }

        // Cover art: embedded, or dropped in the folder.
        let has_cover = catalog.release_has_cover(release);
        if !has_cover {
            issues.push(
                Issue::new(
                    IssueKind::MissingCover,
                    format!("\"{}\" has no cover art", release.title),
                    vec![release.folder.clone()],
                )
                .about(model::EntityKind::Release, release.id),
            );
        }
    }
}

#[cfg(test)]
#[path = "doctor_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "doctor_source_tests.rs"]
mod source_tests;

/// Pairs of artist rows that look like one musician written two ways.
///
/// **Suggestions, and nothing here ever acts on one.** The half of artist
/// identity that has an exact answer — two spellings under one
/// `MUSICBRAINZ_ARTISTID` — is settled in `model::identity` before anything is
/// interned, so anything still standing as two rows by the time this runs is a
/// pair no authority can rule on. Matching on a fragment of a name merges
/// Angus Young with Neil Young; the only safe thing to do with a resemblance is
/// to show it to somebody who knows.
///
/// Two shapes are reported, and each has to earn it.
///
/// **An initialism.** `O. Osbourne` beside `Ozzy Osbourne`: the same final word
/// and one spelling consistently abbreviates the earlier words of the other.
/// Tight enough to stand on its own — the abbreviated spelling usually lives on
/// a different album, so there is nothing else to corroborate it with.
///
/// **A shortened name that shares an album.** `Osbourne` beside `Ozzy
/// Osbourne`, where one name's words end the other's. Loose on its own, which
/// is why it is only reported when the two are credited on **the same release
/// folder**: two people who differ by a dropped first name and appear on one
/// record together are, in practice, one person tagged twice.
///
/// A pair whose two rows carry **different** MusicBrainz identifiers is never
/// reported: that is not a resemblance, it is two people, said so by the only
/// authority on the question.
fn check_same_person(catalog: &Catalog, issues: &mut Vec<Issue>) {
    // Artists with nothing behind them are skipped: a name credited on no
    // track is usually a stray tag, and a report of two strays helps nobody.
    let named: Vec<&model::Artist> = catalog
        .artists
        .iter()
        .filter(|a| !catalog.tracks_of_artist(a.id).is_empty())
        .collect();

    for (at, one) in named.iter().enumerate() {
        for other in named.iter().skip(at + 1) {
            // A current scan merges equivalent UUIDs before creating the rows.
            if let (Some(a), Some(b)) = (&one.mbid, &other.mbid)
                && !crate::musicbrainz::same_id(a, b)
            {
                continue;
            }
            let together = || shares_a_release(catalog, one.id, other.id);
            let why = if initialism(&one.key, &other.key) {
                "the shorter spelling uses initials for given names"
            } else if shortened(&one.key, &other.key)
                && !names_several_people(&one.name)
                && !names_several_people(&other.name)
                && together()
            {
                "one is the other without its first name, and both are credited on one album"
            } else {
                continue;
            };
            // The longer spelling second, so the line reads the way the
            // command that acts on it is typed: the short one gives way.
            let (short, long) = match one.key.len() <= other.key.len() {
                true => (one, other),
                false => (other, one),
            };
            issues.push(
                Issue::new(
                    IssueKind::SameArtistMaybe,
                    format!(
                        "\"{}\" ({}) and \"{}\" ({}): {why}. \
                     If they are, aede merge -- {} {} says so — \
                     nothing in your files changes",
                        short.name,
                        crate::text::plural(catalog.tracks_of_artist(short.id).len(), "track"),
                        long.name,
                        crate::text::plural(catalog.tracks_of_artist(long.id).len(), "track"),
                        text::shell_arg(&short.name),
                        text::shell_arg(&long.name),
                    ),
                    // A couple of files from the lesser spelling, because the way
                    // to settle this is to look at what they are tagged with.
                    catalog
                        .tracks_of_artist(short.id)
                        .iter()
                        .filter_map(|&t| catalog.track(t))
                        .filter_map(|t| catalog.file(t.file_id))
                        .map(|f| f.path.clone())
                        .take(2)
                        .collect(),
                )
                .about(model::EntityKind::Artist, short.id)
                .about(model::EntityKind::Artist, long.id),
            );
        }
    }
}

/// `true` when two normalised names differ only by a first name reduced to its
/// initial: `o osbourne` and `ozzy osbourne`.
///
/// At least one earlier word must be abbreviated, and every abbreviation
/// must run in the same direction for the shorter spelling to be a variant.
fn initialism(one: &str, other: &str) -> bool {
    let (a, b): (Vec<&str>, Vec<&str>) = (
        one.split_whitespace().collect(),
        other.split_whitespace().collect(),
    );
    let (Some((last_a, first_a)), Some((last_b, first_b))) = (a.split_last(), b.split_last())
    else {
        return false;
    };
    let abbreviates = |short: &[&str], full: &[&str]| {
        short.iter().zip(full).all(|(&short, &full)| {
            short == full || (short.chars().count() == 1 && full.starts_with(short))
        })
    };
    last_a == last_b
        && first_a.len() == first_b.len()
        && first_a != first_b
        && (abbreviates(first_a, first_b) || abbreviates(first_b, first_a))
}

/// `true` when one name's words are the tail of the other's: `osbourne` inside
/// `ozzy osbourne`.
///
/// Whole words, never a substring, because a substring match is what merges
/// `Young` into everybody. On its own this is far too loose to act on, which is
/// why its caller also demands a shared release.
fn shortened(one: &str, other: &str) -> bool {
    let (a, b): (Vec<&str>, Vec<&str>) = (one.split(' ').collect(), other.split(' ').collect());
    let (short, long) = if a.len() < b.len() { (a, b) } else { (b, a) };
    !short.is_empty() && short.len() < long.len() && long.ends_with(&short[..])
}

/// `true` when a credit bills several people, as in `Bob & Alice Smith`. Such a line ends with a
/// member's full name without being another spelling of it.
fn names_several_people(name: &str) -> bool {
    name.contains([',', '&', ';', '/', '+'])
        || name.split_whitespace().any(|word| {
            let word = word.trim_end_matches('.');
            [
                "and",
                "with",
                "feat",
                "ft",
                "featuring",
                "vs",
                "et",
                "und",
                "y",
                "i",
            ]
            .iter()
            .any(|join| word.eq_ignore_ascii_case(join))
        })
}

/// `true` when two artists are credited on one and the same release.
fn shares_a_release(catalog: &Catalog, one: Id, other: Id) -> bool {
    let mine: BTreeSet<Id> = catalog.releases_of_artist(one).into_iter().collect();
    catalog
        .releases_of_artist(other)
        .iter()
        .any(|id| mine.contains(id))
}
