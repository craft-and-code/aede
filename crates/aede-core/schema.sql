-- Aède — target relational vocabulary; SQLite remains deferred after M2.
--
-- Production stores remain versioned JSON. This file describes relational
-- concepts for a future migration, not an implemented selectable backend.
-- Rust readers/writers and their compatibility tests define the current format.
--
-- Guiding principle: the model does not say "an album belongs to an artist"
-- but "entities hold roles towards one another". The `credit` and `relation`
-- tables are the core of the system; everything else is just vocabulary.

PRAGMA foreign_keys = ON;
PRAGMA journal_mode = WAL;

-- Account format 1 in accounts.json; sessions are bounded process memory.
-- The first administrator keeps owner 'local'. Other owners are independent
-- of mutable usernames. Do not cascade-delete personal records when disabling
-- an account or require an account for every preserved legacy owner.
CREATE TABLE account (
    id TEXT PRIMARY KEY,
    username TEXT NOT NULL UNIQUE,
    role TEXT NOT NULL CHECK (role IN ('admin', 'user', 'auditor')),
    enabled INTEGER NOT NULL CHECK (enabled IN (0, 1)),
    password_hash TEXT NOT NULL,
    revision INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

-- Optional persistent client keys; public identifiers never authenticate alone.
CREATE TABLE account_api_key (
    id TEXT PRIMARY KEY,
    owner TEXT NOT NULL REFERENCES account (id),
    label TEXT NOT NULL,
    secret_hash TEXT NOT NULL,
    revision INTEGER NOT NULL,
    created_at INTEGER NOT NULL
);

-- Parental format 1 in parental.json, independent of credentials and user.json.
-- A policy belongs to an immutable account owner, but has no account FK: parts
-- restore independently and an unavailable account never deletes its restrictions
-- or usage. Disabled policies retain their settings and ledger. Ordinary client
-- preferences/history resets cannot change these administrator-owned records.
CREATE TABLE parental_policy (
    owner TEXT PRIMARY KEY,
    revision INTEGER NOT NULL CHECK (revision BETWEEN 0 AND 9007199254740991),
    locked_by TEXT, -- Stable supervising administrator, never a client preference
    enabled INTEGER NOT NULL CHECK (enabled IN (0, 1)),
    timezone TEXT NOT NULL, -- IANA zone; bundled Jiff data supplies offline DST rules
    radio_allowed INTEGER NOT NULL CHECK (radio_allowed IN (0, 1)),
    podcasts_allowed INTEGER NOT NULL DEFAULT 1 CHECK (podcasts_allowed IN (0, 1)),
    week_limit_seconds INTEGER CHECK (week_limit_seconds BETWEEN 0 AND 604800)
);

-- Exactly seven rows per policy; Monday is 0 and Sunday is 6. NULL is unlimited,
-- zero forbids listening. The core validates counts and non-overlapping windows.
CREATE TABLE parental_day (
    owner TEXT NOT NULL REFERENCES parental_policy (owner),
    weekday INTEGER NOT NULL CHECK (weekday BETWEEN 0 AND 6),
    limit_seconds INTEGER CHECK (limit_seconds BETWEEN 0 AND 86400),
    PRIMARY KEY (owner, weekday)
) WITHOUT ROWID;

CREATE TABLE parental_window (
    owner TEXT NOT NULL,
    weekday INTEGER NOT NULL CHECK (weekday BETWEEN 0 AND 6),
    position INTEGER NOT NULL CHECK (position BETWEEN 0 AND 7),
    start_minute INTEGER NOT NULL CHECK (start_minute BETWEEN 0 AND 1439),
    end_minute INTEGER NOT NULL CHECK (end_minute BETWEEN 1 AND 1440),
    CHECK (start_minute < end_minute), -- inclusive start, exclusive end; split overnight
    PRIMARY KEY (owner, weekday, position),
    FOREIGN KEY (owner, weekday) REFERENCES parental_day (owner, weekday)
) WITHOUT ROWID;

-- Stable artist keys are intentionally not dense catalogue IDs or foreign keys:
-- missing references remain restricted when a future scan brings them back.
CREATE TABLE parental_blocked_artist (
    owner TEXT NOT NULL REFERENCES parental_policy (owner),
    artist_reference TEXT NOT NULL,
    PRIMARY KEY (owner, artist_reference)
) WITHOUT ROWID;

CREATE TABLE parental_blocked_podcast (
    owner TEXT NOT NULL REFERENCES parental_policy (owner),
    feed TEXT NOT NULL, -- canonical HTTP(S) RSS identity, not an episode enclosure
    PRIMARY KEY (owner, feed)
) WITHOUT ROWID;

-- Settled UTC millisecond intervals are ordered, disjoint unions, retained for
-- 32 days and reprojected through the current timezone. Overlapping voices in
-- a crossfade therefore spend one interval, not their summed audio durations.
-- Core bounds: 256 owners, 8192 settled intervals/owner, 65536 globally, 8 MiB.
CREATE TABLE parental_usage_interval (
    owner TEXT NOT NULL REFERENCES parental_policy (owner),
    start_ms INTEGER NOT NULL CHECK (start_ms >= 0),
    end_ms INTEGER NOT NULL,
    CHECK (start_ms < end_ms AND end_ms - start_ms <= 2764800000),
    PRIMARY KEY (owner, start_ms)
) WITHOUT ROWID;

-- At most eight active, server-generated reservations per owner. Persist before
-- granting audio. Closing refunds only future unused time; expiry/crash retains
-- the whole reserved interval. Lease IDs never authenticate a user or a session.
CREATE TABLE parental_reservation (
    owner TEXT NOT NULL REFERENCES parental_policy (owner),
    lease_id TEXT NOT NULL,
    media_kind TEXT NOT NULL CHECK (media_kind IN ('music', 'radio', 'podcast')),
    track_reference TEXT,
    feed TEXT,
    start_ms INTEGER NOT NULL CHECK (start_ms >= 0),
    end_ms INTEGER NOT NULL,
    consumed_ms INTEGER NOT NULL CHECK (consumed_ms >= 0),
    CHECK (start_ms < end_ms AND end_ms - start_ms <= 10000),
    CHECK (consumed_ms <= end_ms - start_ms),
    CHECK ((media_kind = 'music' AND feed IS NULL)
        OR (media_kind = 'radio' AND track_reference IS NULL AND feed IS NULL)
        OR (media_kind = 'podcast' AND track_reference IS NULL AND feed IS NOT NULL)),
    PRIMARY KEY (owner, lease_id)
) WITHOUT ROWID;

-- ---------------------------------------------------------------------------
-- Physical files
-- ---------------------------------------------------------------------------

CREATE TABLE file (
    id                INTEGER PRIMARY KEY,
    path              TEXT    NOT NULL UNIQUE,
    size              INTEGER NOT NULL,
    -- Unix epoch in seconds, with a separately stored nanosecond fraction.
    -- Both parts and `size` must match before the scanner reuses tags.
    mtime             INTEGER NOT NULL,
    added_at          INTEGER CHECK (added_at >= 0), -- first catalog observation; legacy unknown
    mtime_subseconds  INTEGER CHECK (mtime_subseconds BETWEEN 0 AND 999999999),
    metadata_revision INTEGER CHECK (metadata_revision >= 0), -- parser admission; legacy unknown
    container         TEXT,           -- flac, mp3, mp4, ogg, wav, aiff
    codec             TEXT,           -- flac, mp3, alac, aac, vorbis, opus, pcm
    sample_rate       INTEGER,
    bit_depth         INTEGER,
    channels          INTEGER,
    duration_ms       INTEGER,
    bitrate_kbps      INTEGER,
    lossless          INTEGER NOT NULL DEFAULT 0,
    has_embedded_art  INTEGER NOT NULL DEFAULT 0,
    scanned_at        INTEGER,
    -- What the last integrity check concluded, or NULL when none was ever run.
    -- NULL is not the same as 'nothing_to_check': the first can change, the
    -- second is final for that container.
    integrity_state    TEXT CHECK (integrity_state IN ('intact', 'damaged', 'nothing_to_check')),
    -- How the verdict was reached: flac-frame-crc, ogg-page-crc, none. A frame
    -- checksum proves the container intact; an MD5 of the decoded audio, which
    -- will come with the decoder, proves the music itself intact.
    integrity_method   TEXT,
    integrity_detail   TEXT,           -- where it failed, when it did
    integrity_checked_at INTEGER       -- Unix epoch in seconds
);

CREATE INDEX file_integrity_idx ON file (integrity_state);

CREATE INDEX file_mtime_idx ON file (mtime);

-- Raw tags kept as they are. They allow the whole graph to be rebuilt without
-- re-reading the files, and make it possible to roll back an automatic
-- correction.
CREATE TABLE raw_tag (
    file_id  INTEGER NOT NULL REFERENCES file (id) ON DELETE CASCADE,
    key      TEXT    NOT NULL,
    -- A single field may carry several values (several artists).
    position INTEGER NOT NULL DEFAULT 0,
    value    TEXT    NOT NULL,
    PRIMARY KEY (file_id, key, position)
) WITHOUT ROWID;

-- What another tool measured by decoding the audio, imported and attributed.
--
-- Deliberately a table of its own rather than columns on `file`: these values
-- were not obtained by Aède's own method, and a verdict carries the method
-- that produced it. Keeping them apart is what lets `doctor` notice that two
-- methods disagree — a `Mismatch` here against an `intact` on `file` says the
-- container is sound but the audio inside was re-encoded.
--
-- `size_bytes` and `modified_unix` are the file as it was when it was
-- analysed, and expire the row exactly as the incremental scan expires a read.
-- Every measurement is nullable: NULL is "not measured", which for a peak or a
-- dynamic range is not the same as zero.
--
-- Keyed on the **path** and deliberately not a foreign key onto `file`: a row
-- may describe a file the catalog does not hold yet. Analysing a folder before
-- ever scanning it is a legitimate order of operations, and such a row waits
-- here until the scan brings its file in. `v_file_analysis` is the join for
-- everything else.
CREATE TABLE analysis (
    path             TEXT    NOT NULL,   -- absolute path the tool analysed
    source           TEXT    NOT NULL,   -- 'flaccompagnon'
    source_version   INTEGER NOT NULL,   -- version of that tool's report format
    imported_at      INTEGER NOT NULL,   -- Unix epoch in seconds
    -- JSON retains the same value in an additive result_at_ns_exact decimal
    -- string as well, avoiding f64 rounding without removing the legacy number.
    result_at_ns     INTEGER NOT NULL DEFAULT 0, -- report mtime or measurement completion; zero = unknown
    size_bytes       INTEGER NOT NULL,
    modified_unix    INTEGER NOT NULL,
    source_data      TEXT,               -- complete JSON file entry from the source report
    -- Verdict on the MD5 the encoder wrote in STREAMINFO, as a state and not a
    -- hash: the tool compares and reports. 'Match' is a successful `flac -t`.
    -- Kept in the source's own spelling, unnormalised, because the row belongs
    -- to the source: renaming its vocabulary here would make the catalog claim
    -- a verdict the tool never worded that way.
    md5_state        TEXT CHECK (md5_state IN
                         ('NoSignature', 'Present', 'Match', 'Mismatch', 'Error')),
    md5_detail       TEXT,
    real_bit_depth   INTEGER,            -- depth actually carried, by decoding
    requant_rate     REAL,
    fake_stereo      INTEGER,            -- both channels hold the same signal
    ext_mismatch     INTEGER,            -- extension against the real container
    transcoding      TEXT CHECK (transcoding IN ('none', 'suspected', 'detected')),
    upscaling        INTEGER,            -- lossless built from a lossy source
    upsampling       INTEGER,            -- rate raised above what the content justifies
    summary          TEXT,               -- the tool's own one-word verdict
    detail           TEXT,               -- and the same in a sentence
    cutoff_hz        REAL,               -- where the spectrum stops
    cutoff_ratio     REAL,               -- as a fraction of the Nyquist limit
    dr_db            REAL,
    peak_dbfs        REAL,
    true_peak_dbtp   REAL,
    clipped_samples  INTEGER,
    clip_events      INTEGER,
    clipped          INTEGER,
    error            TEXT,               -- what stopped the analysis of this file
    -- One analysis per path and per source: importing the same report twice
    -- replaces, it does not accumulate.
    PRIMARY KEY (path, source)
) WITHOUT ROWID;

CREATE INDEX analysis_md5_idx ON analysis (md5_state);

-- Imported analyses that describe a file the catalog actually holds, and only
-- those whose row still applies to it. A row that fails the size and date test
-- describes bytes that are no longer there and must never reach a query.
CREATE VIEW v_file_analysis AS
SELECT f.id AS file_id, a.*
FROM analysis a
JOIN file f ON f.path = a.path
WHERE a.size_bytes = f.size AND a.modified_unix = f.mtime;

-- Playback-only derived measurements live in conclusions.json, independently
-- of the rebuildable catalog and the source-attributed analysis table. A
-- method version invalidates measurements when the algorithm changes. NULL
-- integrated_lufs means silence or a layout for which no safe measurement is
-- available; NULL true_peak means the peak is unknown.
CREATE TABLE playback_track_loudness (
    path             TEXT    PRIMARY KEY,
    size_bytes       INTEGER NOT NULL,
    modified_unix    INTEGER NOT NULL,
    modified_subseconds INTEGER CHECK (modified_subseconds BETWEEN 0 AND 999999999),
    dsd_pcm_rate INTEGER NOT NULL DEFAULT 88200 CHECK (dsd_pcm_rate IN (88200, 176400, 352800)),
    method_version   INTEGER NOT NULL,
    integrated_lufs  REAL,
    true_peak        REAL
);

-- A programme is an ordered list of specific file versions. It must be
-- measured as one gated programme, never reconstructed from track LUFS.
CREATE TABLE playback_programme_loudness (
    id               INTEGER PRIMARY KEY,
    method_version   INTEGER NOT NULL,
    integrated_lufs  REAL,
    true_peak        REAL
);

CREATE TABLE playback_programme_file (
    programme_id     INTEGER NOT NULL REFERENCES playback_programme_loudness(id),
    ordinal          INTEGER NOT NULL,
    path             TEXT    NOT NULL,
    size_bytes       INTEGER NOT NULL,
    modified_unix    INTEGER NOT NULL,
    modified_subseconds INTEGER CHECK (modified_subseconds BETWEEN 0 AND 999999999),
    PRIMARY KEY (programme_id, ordinal)
);

-- ---------------------------------------------------------------------------
-- Entities
-- ---------------------------------------------------------------------------

CREATE TABLE artist (
    id             INTEGER PRIMARY KEY,
    name           TEXT NOT NULL,
    sort_name      TEXT,
    -- Normalised key (lowercase, without diacritics or leading article): this
    -- is what brings "The Beatles" and "Beatles, The" together.
    key            TEXT NOT NULL,
    mbid           TEXT UNIQUE,
    kind           TEXT,             -- person | group | orchestra | choir
    disambiguation TEXT,
    -- Imported biography (Wikipedia through Wikidata). The licence is stored
    -- alongside the text: CC BY-SA requires attribution and propagates to
    -- translations.
    bio_text       TEXT,
    bio_lang       TEXT,
    bio_source_url TEXT,
    bio_license    TEXT,
    bio_fetched_at INTEGER
);

CREATE INDEX artist_key_idx ON artist (key);

CREATE TABLE label (
    id             INTEGER PRIMARY KEY,
    name           TEXT NOT NULL,
    key            TEXT NOT NULL,
    mbid           TEXT UNIQUE,
    -- Imported biography, kept with the attribution its licence requires.
    bio_text       TEXT,
    bio_lang       TEXT,
    bio_source_url TEXT,
    bio_license    TEXT,
    bio_fetched_at INTEGER
);

CREATE TABLE release (
    id                 INTEGER PRIMARY KEY,
    title              TEXT NOT NULL,
    key                TEXT NOT NULL,
    -- NULL for a multi-artist compilation: that is what defines one.
    album_artist_id    INTEGER REFERENCES artist (id) ON DELETE SET NULL,
    date               TEXT,          -- possibly partial ISO date: 1986-03
    year               INTEGER,
    catalog_number     TEXT,
    barcode            TEXT,
    media              TEXT,          -- CD, Vinyl, Digital Media…
    mbid               TEXT,
    release_group_mbid TEXT,
    is_compilation     INTEGER NOT NULL DEFAULT 0,
    folder             TEXT,
    cover_path         TEXT,
    -- Confidence in the MusicBrainz identification, from 0 to 1. Below a
    -- threshold, the entry is offered for manual validation rather than
    -- applied.
    match_confidence   REAL,
    match_source       TEXT           -- tags | musicbrainz | acoustid | manual
);

CREATE INDEX release_key_idx  ON release (key);
CREATE INDEX release_year_idx ON release (year);

CREATE TABLE release_label (
    release_id     INTEGER NOT NULL REFERENCES release (id) ON DELETE CASCADE,
    label_id       INTEGER NOT NULL REFERENCES label (id)   ON DELETE CASCADE,
    catalog_number TEXT,
    PRIMARY KEY (release_id, label_id)
) WITHOUT ROWID;

CREATE TABLE track (
    id          INTEGER PRIMARY KEY,
    file_id     INTEGER NOT NULL REFERENCES file (id) ON DELETE CASCADE,
    release_id  INTEGER REFERENCES release (id) ON DELETE SET NULL,
    title       TEXT NOT NULL,
    disc_no     INTEGER,
    track_no    INTEGER,
    duration_ms INTEGER,
    isrc        TEXT,
    mbid        TEXT,                -- MusicBrainz recording
    bpm         REAL,
    musical_key TEXT,
    -- Filled in by audio analysis (milestone M2), in relative LUFS.
    replaygain_track_gain REAL,
    replaygain_album_gain REAL
);

CREATE INDEX track_release_idx ON track (release_id, disc_no, track_no);
CREATE INDEX track_file_idx    ON track (file_id);

CREATE TABLE genre (
    id   INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    key  TEXT NOT NULL UNIQUE,
    -- Keep genre, style and mood apart: they describe different attributes.
    kind TEXT DEFAULT 'genre'
);

-- ---------------------------------------------------------------------------
-- The graph
-- ---------------------------------------------------------------------------

-- Who does what, on what. `entity_kind` is either 'track' or 'release'.
CREATE TABLE credit (
    id          INTEGER PRIMARY KEY,
    artist_id   INTEGER NOT NULL REFERENCES artist (id) ON DELETE CASCADE,
    entity_kind TEXT    NOT NULL,
    entity_id   INTEGER NOT NULL,
    -- main, album, composer, conductor, producer, engineer, guitar, drums…
    role        TEXT    NOT NULL,
    position    INTEGER,
    source      TEXT    NOT NULL DEFAULT 'tags',
    UNIQUE (artist_id, entity_kind, entity_id, role)
);

CREATE INDEX credit_entity_idx ON credit (entity_kind, entity_id);
CREATE INDEX credit_artist_idx ON credit (artist_id);

-- Typed links between entities. This is where MusicBrainz relations will
-- land: member_of, founded, signed_to, married_to, collaborated…
CREATE TABLE relation (
    id          INTEGER PRIMARY KEY,
    source_kind TEXT    NOT NULL,
    source_id   INTEGER NOT NULL,
    target_kind TEXT    NOT NULL,
    target_id   INTEGER NOT NULL,
    kind        TEXT    NOT NULL,
    attribute   TEXT,                 -- instrument, role refinement
    begin_date  TEXT,
    end_date    TEXT,
    -- Number of observed occurrences: ranks the links by strength.
    weight      INTEGER NOT NULL DEFAULT 1,
    source      TEXT    NOT NULL DEFAULT 'tags',
    UNIQUE (source_kind, source_id, target_kind, target_id, kind, attribute)
);

CREATE INDEX relation_source_idx ON relation (source_kind, source_id, kind);
CREATE INDEX relation_target_idx ON relation (target_kind, target_id, kind);

CREATE TABLE entity_genre (
    genre_id    INTEGER NOT NULL REFERENCES genre (id) ON DELETE CASCADE,
    entity_kind TEXT    NOT NULL,
    entity_id   INTEGER NOT NULL,
    weight      REAL    NOT NULL DEFAULT 1.0,
    source      TEXT    NOT NULL DEFAULT 'tags',
    PRIMARY KEY (genre_id, entity_kind, entity_id)
) WITHOUT ROWID;

-- ---------------------------------------------------------------------------
-- Full-text search
-- ---------------------------------------------------------------------------

-- A single index for every entity: search is unified on the interface side.
-- `content` carries the already normalised text (without accents), `display`
-- the original text to show.
CREATE VIRTUAL TABLE search USING fts5 (
    content,
    display UNINDEXED,
    entity_kind UNINDEXED,
    entity_id UNINDEXED,
    tokenize = 'unicode61 remove_diacritics 2'
);

-- ---------------------------------------------------------------------------
-- Convenience views
-- ---------------------------------------------------------------------------

CREATE VIEW v_release_summary AS
SELECT
    r.id,
    r.title,
    r.year,
    COALESCE(a.name, 'Various Artists') AS album_artist,
    COUNT(t.id)                         AS track_count,
    SUM(t.duration_ms)                  AS duration_ms,
    SUM(f.size)                         AS bytes
FROM release r
LEFT JOIN artist a ON a.id = r.album_artist_id
LEFT JOIN track  t ON t.release_id = r.id
LEFT JOIN file   f ON f.id = t.file_id
GROUP BY r.id;

-- Every release an artist appears on, whatever the role: this is the query
-- behind the "click on a musician" navigation.
CREATE VIEW v_artist_appearances AS
SELECT DISTINCT
    c.artist_id,
    COALESCE(t.release_id, c.entity_id) AS release_id,
    c.role
FROM credit c
LEFT JOIN track t ON c.entity_kind = 'track' AND t.id = c.entity_id
WHERE c.entity_kind = 'release' OR t.release_id IS NOT NULL;

-- ---------------------------------------------------------------------------
-- Metadata about the catalog itself
-- ---------------------------------------------------------------------------

CREATE TABLE meta (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
) WITHOUT ROWID;

INSERT INTO meta (key, value) VALUES ('format_version', '1');

CREATE TABLE root (
    path       TEXT PRIMARY KEY,
    added_at   INTEGER,
    scanned_at INTEGER
) WITHOUT ROWID;

-- ---------------------------------------------------------------------------
-- Optional personal-reference evidence and explicit reattachment history
-- ---------------------------------------------------------------------------

-- `user.json` stores these as optional `track_identities` and `relinks` arrays.
-- Missing arrays in existing user files mean no evidence and no decisions;
-- filenames alone must never invent a relocation. Evidence is shared file
-- metadata, while every reattachment applies to precisely one owner.
-- Paths deliberately have no file foreign key: missing files retain evidence
-- and personal records while a removable drive is absent or a file is moved.
CREATE TABLE user_track_identity (
    path         TEXT PRIMARY KEY,
    size         INTEGER NOT NULL,
    codec        TEXT NOT NULL,
    duration_ms  INTEGER,
    sample_rate  INTEGER,
    bit_depth    INTEGER,
    channels     INTEGER,
    fingerprint  TEXT
) WITHOUT ROWID;

CREATE TABLE user_track_identity_tag (
    path      TEXT NOT NULL REFERENCES user_track_identity (path) ON DELETE CASCADE,
    key       TEXT NOT NULL,
    position  INTEGER NOT NULL,
    value     TEXT NOT NULL,
    PRIMARY KEY (path, key, position)
) WITHOUT ROWID;

-- This journal is an audit trail, never a list of operations replayed on import.
-- The flat before-snapshot contains only this owner's annotations, recent plays,
-- all-time counts, client scrobbles, ordered playlist entries and relation
-- annotations at the source reference. Undo checks
-- that destination records still equal the moved snapshot and refuses newer
-- edits/listens or source conflicts. An undone track decision also suppresses
-- later heuristic relocation back to the same destination.
CREATE TABLE user_relink (
    id            INTEGER PRIMARY KEY,
    origin_id     INTEGER NOT NULL, -- retained when import reassigns a local ID
    owner         TEXT NOT NULL,
    from_reference TEXT NOT NULL,
    to_reference   TEXT NOT NULL,
    at            INTEGER NOT NULL,
    undone_at     INTEGER,
    before_json   TEXT NOT NULL
);

CREATE INDEX user_relink_owner_idx ON user_relink (owner, id);

-- Optional ordered static playlists in user.json format 2. References have no
-- catalog foreign key: unavailable music remains selected until an explicit
-- edit or reattachment. A track may occur at several positions.
CREATE TABLE user_playlist (
    owner TEXT NOT NULL,
    id TEXT NOT NULL,
    name TEXT NOT NULL,
    comment TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (owner, id)
) WITHOUT ROWID;

CREATE TABLE user_playlist_entry (
    owner TEXT NOT NULL,
    playlist_id TEXT NOT NULL,
    position INTEGER NOT NULL,
    track_reference TEXT NOT NULL,
    PRIMARY KEY (owner, playlist_id, position),
    FOREIGN KEY (owner, playlist_id) REFERENCES user_playlist (owner, id)
) WITHOUT ROWID;

-- Client-declared listening reports carry a timestamp, but no measured played
-- duration or completion verdict. Keep them apart from acknowledged PCM plays.
-- Equal timestamps remain separate events. All-time counts survive retention.
CREATE TABLE user_scrobble (
    id INTEGER PRIMARY KEY,
    owner TEXT NOT NULL,
    track_reference TEXT NOT NULL,
    at_ms INTEGER NOT NULL
);

CREATE INDEX user_scrobble_owner_idx ON user_scrobble (owner, at_ms);

-- Client-declared transport state is separate from native source-bound checkpoints.
-- One queue per owner, ordered duplicate references retained; saving creates no Play.
CREATE TABLE user_client_queue (
    owner TEXT PRIMARY KEY,
    current_reference TEXT,
    position_ms INTEGER NOT NULL CHECK (position_ms BETWEEN 0 AND 9007199254740991),
    changed_by TEXT NOT NULL,
    updated_at INTEGER NOT NULL
) WITHOUT ROWID;

CREATE TABLE user_client_queue_entry (
    owner TEXT NOT NULL REFERENCES user_client_queue (owner),
    position INTEGER NOT NULL,
    track_reference TEXT NOT NULL,
    PRIMARY KEY (owner, position)
) WITHOUT ROWID;

-- Optional native-player checkpoints in user.json format 2. One profile is one
-- explicit device/session choice; loading/restoring it never starts audio or
-- records a listen. Size/timestamp evidence must match before explicit resume.
-- Queue occurrence IDs distinguish intentional duplicate tracks and remain
-- stable while entries are reordered. Completed queues have no current cursor.
CREATE TABLE user_playback_state (
    album_dsp INTEGER NOT NULL DEFAULT 0 CHECK (album_dsp IN (0, 1)),
    owner TEXT NOT NULL,
    profile TEXT NOT NULL,
    session_id TEXT NOT NULL,
    revision INTEGER NOT NULL CHECK (revision BETWEEN 1 AND 9007199254740991),
    current_occurrence INTEGER,
    position_ms INTEGER NOT NULL,
    normalize TEXT NOT NULL CHECK (normalize IN ('off', 'track', 'album')),
    assume_alac_layout INTEGER NOT NULL DEFAULT 0 CHECK (assume_alac_layout IN (0, 1)),
    dsd_pcm_rate INTEGER NOT NULL DEFAULT 88200 CHECK (dsd_pcm_rate IN (88200, 176400, 352800)),
    sample_rate INTEGER CHECK (sample_rate BETWEEN 8000 AND 384000),
    bass_db REAL NOT NULL,
    treble_db REAL NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (owner, profile)
) WITHOUT ROWID;

CREATE TABLE user_playback_entry (
    owner TEXT NOT NULL,
    profile TEXT NOT NULL,
    position INTEGER NOT NULL,
    occurrence INTEGER NOT NULL CHECK (occurrence BETWEEN 1 AND 9007199254740991),
    track_reference TEXT NOT NULL,
    size INTEGER NOT NULL,
    mtime INTEGER NOT NULL,
    mtime_ns INTEGER,
    cue_start_frame INTEGER,
    cue_end_frame INTEGER,
    CHECK (
        (cue_start_frame IS NULL AND cue_end_frame IS NULL)
        OR (cue_start_frame IS NOT NULL AND cue_end_frame IS NOT NULL
            AND cue_start_frame >= 0 AND cue_start_frame < cue_end_frame
            AND cue_end_frame <= 317520000
            AND cue_start_frame % 588 = 0 AND cue_end_frame % 588 = 0)
    ),
    PRIMARY KEY (owner, profile, position),
    UNIQUE (owner, profile, occurrence),
    FOREIGN KEY (owner, profile) REFERENCES user_playback_state (owner, profile)
) WITHOUT ROWID;

-- Optional application-owned preferences; credentials belong to accounts.
CREATE TABLE user_client_preference (
    owner TEXT NOT NULL,
    key TEXT NOT NULL,
    value TEXT NOT NULL,
    PRIMARY KEY (owner, key)
) WITHOUT ROWID;

-- `user.json` counts retain all-time native/scrobble totals independently of recent events.
-- completed_count is additive and optional in legacy JSON; only retained confirmed visits seed it.
CREATE TABLE user_listening_count (
    owner TEXT NOT NULL,
    track_reference TEXT NOT NULL,
    count INTEGER NOT NULL CHECK(count >= 0),
    completed_count INTEGER NOT NULL DEFAULT 0 CHECK(completed_count >= 0 AND completed_count <= count),
    native_ms INTEGER CHECK(native_ms >= 0),
    native_count INTEGER CHECK(native_count >= 0 AND native_count <= count),
    last_played INTEGER NOT NULL,
    PRIMARY KEY (owner, track_reference)
) WITHOUT ROWID;

-- Optional future native-history aggregates: at most 35 days of UTC 15-minute intervals per owner.
CREATE TABLE user_native_listening_bucket (
    owner TEXT NOT NULL,
    start_at INTEGER NOT NULL CHECK(start_at >= 0 AND start_at % 900 = 0),
    ms INTEGER NOT NULL CHECK(ms >= 0),
    visits INTEGER NOT NULL CHECK(visits >= 0),
    PRIMARY KEY (owner, start_at)
) WITHOUT ROWID;

CREATE TABLE user_native_listening_coverage (
    owner TEXT PRIMARY KEY,
    since INTEGER,
    updated_at INTEGER NOT NULL,
    CHECK(since IS NULL OR since <= updated_at)
) WITHOUT ROWID;

-- Radio/podcast observations are client declarations, separate from native music history.
-- Durable totals survive expiry of the one-day retry journal; backup merges use maxima.
CREATE TABLE user_external_listening_total (
    owner TEXT NOT NULL,
    kind TEXT NOT NULL CHECK(kind IN ('radio', 'podcast')),
    key TEXT NOT NULL,
    title TEXT NOT NULL,
    duration_ms INTEGER NOT NULL CHECK(duration_ms >= 0),
    listens INTEGER NOT NULL CHECK(listens >= 0),
    first_at INTEGER NOT NULL,
    last_at INTEGER NOT NULL CHECK(last_at >= first_at),
    PRIMARY KEY (owner, kind, key)
) WITHOUT ROWID;

CREATE TABLE user_external_listening_session (
    owner TEXT NOT NULL,
    event_id TEXT NOT NULL,
    kind TEXT NOT NULL CHECK(kind IN ('radio', 'podcast')),
    key TEXT NOT NULL,
    title TEXT NOT NULL,
    started_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    duration_ms INTEGER NOT NULL CHECK(duration_ms BETWEEN 0 AND 86400000),
    PRIMARY KEY (owner, event_id)
) WITHOUT ROWID;

-- Personal JSON format 3: old name-based rows receive deterministic migration IDs.
-- IDs are not account credentials and never bypass owner-scoped resolution.
-- expression holds a smart query or a versioned manual-v1 membership document.
-- The retained smart rule is metadata; query evaluation uses the explicit track set.
CREATE TABLE collection (
    id TEXT PRIMARY KEY,
    owner TEXT NOT NULL,
    name TEXT NOT NULL,
    expression TEXT NOT NULL,
    favourite INTEGER NOT NULL DEFAULT 0 CHECK (favourite IN (0, 1)),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
-- The JSON reader also enforces one normalized name per owner.

-- Catalogue format 2: cached preferred-area TOC belongs to the physical file;
-- selected source boundaries belong to a track, never to an invented pathname.
CREATE TABLE sacd_track_source (
    track_id INTEGER PRIMARY KEY REFERENCES track(id),
    area INTEGER NOT NULL CHECK(area BETWEEN 0 AND 1),
    source_track INTEGER NOT NULL CHECK(source_track BETWEEN 0 AND 254),
    first_frame INTEGER NOT NULL CHECK(first_frame >= 0),
    frames INTEGER NOT NULL CHECK(frames > 0)
);
CREATE TABLE sacd_cached_track (
    file_id INTEGER NOT NULL REFERENCES file(id),
    area INTEGER NOT NULL,
    source_track INTEGER NOT NULL,
    first_frame INTEGER NOT NULL,
    frames INTEGER NOT NULL,
    number INTEGER NOT NULL,
    title TEXT,
    PRIMARY KEY(file_id, area, source_track)
);

-- Catalogue format 3: internal member coordinates never replace a host path.
CREATE TABLE data_image_member (
    file_id INTEGER NOT NULL REFERENCES file(id),
    member_path TEXT NOT NULL,
    filesystem TEXT NOT NULL CHECK(filesystem IN ('iso9660', 'joliet', 'rock-ridge', 'udf-1.02')),
    size INTEGER NOT NULL CHECK(size >= 0),
    metadata_json TEXT NOT NULL,
    PRIMARY KEY(file_id, member_path)
);
CREATE TABLE data_image_track_source (
    track_id INTEGER PRIMARY KEY REFERENCES track(id),
    file_id INTEGER NOT NULL REFERENCES file(id),
    member_path TEXT NOT NULL,
    FOREIGN KEY(file_id, member_path) REFERENCES data_image_member(file_id, member_path)
);

-- Optional user.json.listen_later: no source-byte mutation or automatic relocation.
-- Generation remains decimal text so nanosecond admission never loses JSON precision.
CREATE TABLE user_listen_later (
    owner TEXT NOT NULL,
    reference TEXT NOT NULL,
    generation TEXT NOT NULL,
    added_at INTEGER NOT NULL,
    PRIMARY KEY(owner, reference)
) WITHOUT ROWID;
CREATE TABLE user_listen_later_track (
    owner TEXT NOT NULL,
    entry_reference TEXT NOT NULL,
    reference TEXT NOT NULL,
    revision TEXT NOT NULL,
    end_us INTEGER,
    limited INTEGER NOT NULL CHECK(limited IN (0, 1)),
    PRIMARY KEY(owner, entry_reference, reference),
    FOREIGN KEY(owner, entry_reference) REFERENCES user_listen_later(owner, reference)
) WITHOUT ROWID;
CREATE TABLE user_listen_later_span (
    owner TEXT NOT NULL,
    entry_reference TEXT NOT NULL,
    track_reference TEXT NOT NULL,
    start_us INTEGER NOT NULL,
    end_us INTEGER NOT NULL CHECK(end_us > start_us),
    PRIMARY KEY(owner, entry_reference, track_reference, start_us),
    FOREIGN KEY(owner, entry_reference, track_reference) REFERENCES user_listen_later_track(owner, entry_reference, reference)
) WITHOUT ROWID;
CREATE TABLE user_source_completion (
    owner TEXT NOT NULL,
    reference TEXT NOT NULL,
    revision TEXT NOT NULL,
    at INTEGER NOT NULL,
    PRIMARY KEY(owner, reference)
) WITHOUT ROWID;

-- Independently versioned integrity.json (v1), included in portable backup v5.
-- A physical path can outlive its current catalogue entry. Metadata stamps are
-- local freshness hints, not portable cryptographic proof. First references
-- are immutable observations, not authenticated original-disc certificates.
CREATE TABLE integrity_state (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    legacy_captured INTEGER NOT NULL CHECK (legacy_captured IN (0, 1))
); -- once retained/restored, legacy derived EAC caches cannot replace references
CREATE TABLE integrity_file (
    path TEXT PRIMARY KEY,
    reference_digest_json TEXT, -- original MD5, CRC32, SHA-256; never adopted after mismatch
    reference_at INTEGER,
    observation_json TEXT NOT NULL -- last run/time/status/digest/source stamp/optional exact PCM
);
CREATE TABLE integrity_rip_reference (
    edition_ref TEXT NOT NULL,
    track_ref TEXT NOT NULL,
    digest_json TEXT NOT NULL,
    PRIMARY KEY (edition_ref, track_ref)
) WITHOUT ROWID;
CREATE TABLE integrity_run (
    id INTEGER PRIMARY KEY,
    selection TEXT NOT NULL,
    audio INTEGER NOT NULL,
    only_missing INTEGER NOT NULL,
    started_at INTEGER NOT NULL,
    finished_at INTEGER,
    done INTEGER NOT NULL,
    total INTEGER NOT NULL,
    cancelled INTEGER NOT NULL,
    counts_json TEXT NOT NULL
); -- latest 32 summaries; file/rip references are not pruned with run history


-- Account-private inventory vocabulary, persisted in user.json format 4 rather than the scanned SQLite catalogue.
-- Edition/condition/wear/acquisition/expected/details/money remain complete typed JSON values.
CREATE TABLE physical_copy (
    owner TEXT NOT NULL,
    id TEXT NOT NULL,
    revision INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    parent_id TEXT,
    item_json TEXT NOT NULL,
    PRIMARY KEY (owner, id),
    FOREIGN KEY (owner, parent_id) REFERENCES physical_copy(owner, id)
);
CREATE TABLE physical_loan (
    owner TEXT NOT NULL,
    copy_id TEXT NOT NULL,
    ordinal INTEGER NOT NULL,
    loan_json TEXT NOT NULL,
    PRIMARY KEY (owner, copy_id, ordinal),
    FOREIGN KEY (owner, copy_id) REFERENCES physical_copy(owner, id)
);
CREATE TABLE physical_photo (
    owner TEXT NOT NULL,
    copy_id TEXT NOT NULL,
    id TEXT NOT NULL,
    ordinal INTEGER NOT NULL,
    metadata_json TEXT NOT NULL,
    PRIMARY KEY (owner, copy_id, id),
    FOREIGN KEY (owner, copy_id) REFERENCES physical_copy(owner, id)
); -- exact private binary originals are included by backup envelope 6
