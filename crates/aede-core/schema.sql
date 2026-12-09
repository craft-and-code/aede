CREATE TABLE IF NOT EXISTS catalog_header (
        singleton INTEGER PRIMARY KEY CHECK(singleton=1),
        payload TEXT NOT NULL, revision INTEGER NOT NULL,
        scanned_at INTEGER NOT NULL, track_count INTEGER NOT NULL
    );
    CREATE TABLE IF NOT EXISTS track_text (id INTEGER PRIMARY KEY, searchable TEXT NOT NULL);
    CREATE VIRTUAL TABLE IF NOT EXISTS track_search USING fts5(
        searchable, content='track_text', content_rowid='id', tokenize='trigram'
    );

-- Executed catalogue schema v2. Personal/account data is NOT stored here.
-- Scalar columns are authoritative; metadata_json holds tags, variable and unknown fields.
-- catalog_row is a compatibility codec view, never a stored duplicate payload.

CREATE TABLE catalog_entity (kind TEXT NOT NULL, id INTEGER NOT NULL CHECK(id>=0), PRIMARY KEY(kind,id)) STRICT, WITHOUT ROWID;

CREATE TABLE "file" (
  ordinal INTEGER PRIMARY KEY CHECK(ordinal>=0),
  "path" TEXT NOT NULL,
  "size" INTEGER NOT NULL,
  "mtime" INTEGER NOT NULL,
  "codec" TEXT NOT NULL,
  "container" TEXT NOT NULL,
  "sample_rate" INTEGER,
  "bit_depth" INTEGER,
  "channels" INTEGER,
  "duration_ms" INTEGER,
  "bitrate_kbps" INTEGER,
  "lossless" INTEGER NOT NULL CHECK("lossless" IN (0,1)),
  "has_embedded_art" INTEGER NOT NULL CHECK("has_embedded_art" IN (0,1)),
  "lyrics_path" TEXT,
  metadata_json TEXT NOT NULL CHECK(json_valid(metadata_json) AND json_type(metadata_json)='object')
) STRICT;

CREATE TABLE "artist" (
  ordinal INTEGER PRIMARY KEY CHECK(ordinal>=0),
  "name" TEXT NOT NULL,
  "sort_name" TEXT NOT NULL,
  "key" TEXT NOT NULL,
  "mbid" TEXT,
  metadata_json TEXT NOT NULL CHECK(json_valid(metadata_json) AND json_type(metadata_json)='object'),
  entity_kind TEXT GENERATED ALWAYS AS ('artist') VIRTUAL,
  FOREIGN KEY(entity_kind,ordinal) REFERENCES catalog_entity(kind,id) DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE TABLE "artist_aliases" (
  owner INTEGER NOT NULL,
  position INTEGER NOT NULL CHECK(position>=0),
  value TEXT NOT NULL,
  PRIMARY KEY(owner,position),
  FOREIGN KEY(owner) REFERENCES "artist"(ordinal) DEFERRABLE INITIALLY DEFERRED
) STRICT, WITHOUT ROWID;

CREATE TABLE "release" (
  ordinal INTEGER PRIMARY KEY CHECK(ordinal>=0),
  "title" TEXT NOT NULL,
  "key" TEXT NOT NULL,
  "album_artist_id" INTEGER,
  "date" TEXT,
  "year" INTEGER,
  "catalog_number" TEXT,
  "barcode" TEXT,
  "media" TEXT,
  "mbid" TEXT,
  "release_group_mbid" TEXT,
  "release_group_id" INTEGER,
  "is_compilation" INTEGER NOT NULL CHECK("is_compilation" IN (0,1)),
  "folder" TEXT NOT NULL,
  "cover_path" TEXT,
  metadata_json TEXT NOT NULL CHECK(json_valid(metadata_json) AND json_type(metadata_json)='object'),
  entity_kind TEXT GENERATED ALWAYS AS ('release') VIRTUAL,
  FOREIGN KEY(entity_kind,ordinal) REFERENCES catalog_entity(kind,id) DEFERRABLE INITIALLY DEFERRED,
  FOREIGN KEY("album_artist_id") REFERENCES "artist"(ordinal) DEFERRABLE INITIALLY DEFERRED,
  FOREIGN KEY("release_group_id") REFERENCES "release_group"(ordinal) DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE TABLE "release_label_ids" (
  owner INTEGER NOT NULL,
  position INTEGER NOT NULL CHECK(position>=0),
  value INTEGER NOT NULL,
  PRIMARY KEY(owner,position),
  FOREIGN KEY(owner) REFERENCES "release"(ordinal) DEFERRABLE INITIALLY DEFERRED,
  FOREIGN KEY(value) REFERENCES "label"(ordinal) DEFERRABLE INITIALLY DEFERRED
) STRICT, WITHOUT ROWID;

CREATE TABLE "release_track_ids" (
  owner INTEGER NOT NULL,
  position INTEGER NOT NULL CHECK(position>=0),
  value INTEGER NOT NULL,
  PRIMARY KEY(owner,position),
  FOREIGN KEY(owner) REFERENCES "release"(ordinal) DEFERRABLE INITIALLY DEFERRED,
  FOREIGN KEY(value) REFERENCES "track"(ordinal) DEFERRABLE INITIALLY DEFERRED
) STRICT, WITHOUT ROWID;

CREATE TABLE "release_group" (
  ordinal INTEGER PRIMARY KEY CHECK(ordinal>=0),
  "title" TEXT NOT NULL,
  "key" TEXT NOT NULL,
  "mbid" TEXT NOT NULL,
  metadata_json TEXT NOT NULL CHECK(json_valid(metadata_json) AND json_type(metadata_json)='object'),
  entity_kind TEXT GENERATED ALWAYS AS ('release_group') VIRTUAL,
  FOREIGN KEY(entity_kind,ordinal) REFERENCES catalog_entity(kind,id) DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE TABLE "release_group_release_ids" (
  owner INTEGER NOT NULL,
  position INTEGER NOT NULL CHECK(position>=0),
  value INTEGER NOT NULL,
  PRIMARY KEY(owner,position),
  FOREIGN KEY(owner) REFERENCES "release_group"(ordinal) DEFERRABLE INITIALLY DEFERRED,
  FOREIGN KEY(value) REFERENCES "release"(ordinal) DEFERRABLE INITIALLY DEFERRED
) STRICT, WITHOUT ROWID;

CREATE TABLE "track" (
  ordinal INTEGER PRIMARY KEY CHECK(ordinal>=0),
  "file_id" INTEGER NOT NULL,
  "release_id" INTEGER,
  "recording_id" INTEGER NOT NULL,
  "title" TEXT NOT NULL,
  "disc_no" INTEGER,
  "track_no" INTEGER,
  "duration_ms" INTEGER,
  "isrc" TEXT,
  "mbid" TEXT,
  metadata_json TEXT NOT NULL CHECK(json_valid(metadata_json) AND json_type(metadata_json)='object'),
  entity_kind TEXT GENERATED ALWAYS AS ('track') VIRTUAL,
  FOREIGN KEY(entity_kind,ordinal) REFERENCES catalog_entity(kind,id) DEFERRABLE INITIALLY DEFERRED,
  FOREIGN KEY("file_id") REFERENCES "file"(ordinal) DEFERRABLE INITIALLY DEFERRED,
  FOREIGN KEY("release_id") REFERENCES "release"(ordinal) DEFERRABLE INITIALLY DEFERRED,
  FOREIGN KEY("recording_id") REFERENCES "recording"(ordinal) DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE TABLE "recording" (
  ordinal INTEGER PRIMARY KEY CHECK(ordinal>=0),
  "title" TEXT NOT NULL,
  "key" TEXT NOT NULL,
  "isrc" TEXT,
  "mbid" TEXT,
  metadata_json TEXT NOT NULL CHECK(json_valid(metadata_json) AND json_type(metadata_json)='object'),
  entity_kind TEXT GENERATED ALWAYS AS ('recording') VIRTUAL,
  FOREIGN KEY(entity_kind,ordinal) REFERENCES catalog_entity(kind,id) DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE TABLE "recording_track_ids" (
  owner INTEGER NOT NULL,
  position INTEGER NOT NULL CHECK(position>=0),
  value INTEGER NOT NULL,
  PRIMARY KEY(owner,position),
  FOREIGN KEY(owner) REFERENCES "recording"(ordinal) DEFERRABLE INITIALLY DEFERRED,
  FOREIGN KEY(value) REFERENCES "track"(ordinal) DEFERRABLE INITIALLY DEFERRED
) STRICT, WITHOUT ROWID;

CREATE TABLE "recording_work_ids" (
  owner INTEGER NOT NULL,
  position INTEGER NOT NULL CHECK(position>=0),
  value INTEGER NOT NULL,
  PRIMARY KEY(owner,position),
  FOREIGN KEY(owner) REFERENCES "recording"(ordinal) DEFERRABLE INITIALLY DEFERRED,
  FOREIGN KEY(value) REFERENCES "work"(ordinal) DEFERRABLE INITIALLY DEFERRED
) STRICT, WITHOUT ROWID;

CREATE TABLE "work" (
  ordinal INTEGER PRIMARY KEY CHECK(ordinal>=0),
  "title" TEXT NOT NULL,
  "key" TEXT NOT NULL,
  "mbid" TEXT NOT NULL,
  metadata_json TEXT NOT NULL CHECK(json_valid(metadata_json) AND json_type(metadata_json)='object'),
  entity_kind TEXT GENERATED ALWAYS AS ('work') VIRTUAL,
  FOREIGN KEY(entity_kind,ordinal) REFERENCES catalog_entity(kind,id) DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE TABLE "work_recording_ids" (
  owner INTEGER NOT NULL,
  position INTEGER NOT NULL CHECK(position>=0),
  value INTEGER NOT NULL,
  PRIMARY KEY(owner,position),
  FOREIGN KEY(owner) REFERENCES "work"(ordinal) DEFERRABLE INITIALLY DEFERRED,
  FOREIGN KEY(value) REFERENCES "recording"(ordinal) DEFERRABLE INITIALLY DEFERRED
) STRICT, WITHOUT ROWID;

CREATE TABLE "label" (
  ordinal INTEGER PRIMARY KEY CHECK(ordinal>=0),
  "name" TEXT NOT NULL,
  "key" TEXT NOT NULL,
  "mbid" TEXT,
  metadata_json TEXT NOT NULL CHECK(json_valid(metadata_json) AND json_type(metadata_json)='object'),
  entity_kind TEXT GENERATED ALWAYS AS ('label') VIRTUAL,
  FOREIGN KEY(entity_kind,ordinal) REFERENCES catalog_entity(kind,id) DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE TABLE "genre" (
  ordinal INTEGER PRIMARY KEY CHECK(ordinal>=0),
  "name" TEXT NOT NULL,
  "key" TEXT NOT NULL,
  metadata_json TEXT NOT NULL CHECK(json_valid(metadata_json) AND json_type(metadata_json)='object'),
  entity_kind TEXT GENERATED ALWAYS AS ('genre') VIRTUAL,
  FOREIGN KEY(entity_kind,ordinal) REFERENCES catalog_entity(kind,id) DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE TABLE "credit" (
  ordinal INTEGER PRIMARY KEY CHECK(ordinal>=0),
  "artist_id" INTEGER NOT NULL,
  "entity_kind" TEXT NOT NULL,
  "entity_id" INTEGER NOT NULL,
  "role" TEXT NOT NULL,
  "credited_as" TEXT,
  "began" TEXT,
  "ended" TEXT,
  "order" INTEGER,
  "source" TEXT NOT NULL,
  "source_id" TEXT,
  metadata_json TEXT NOT NULL CHECK(json_valid(metadata_json) AND json_type(metadata_json)='object'),
  FOREIGN KEY("artist_id") REFERENCES "artist"(ordinal) DEFERRABLE INITIALLY DEFERRED,
  FOREIGN KEY(entity_kind,entity_id) REFERENCES catalog_entity(kind,id) DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE TABLE "relation" (
  ordinal INTEGER PRIMARY KEY CHECK(ordinal>=0),
  "source_kind" TEXT NOT NULL,
  "source_id" INTEGER NOT NULL,
  "target_kind" TEXT NOT NULL,
  "target_id" INTEGER NOT NULL,
  "kind" TEXT NOT NULL,
  "weight" INTEGER NOT NULL,
  "source" TEXT NOT NULL,
  metadata_json TEXT NOT NULL CHECK(json_valid(metadata_json) AND json_type(metadata_json)='object'),
  FOREIGN KEY(source_kind,source_id) REFERENCES catalog_entity(kind,id) DEFERRABLE INITIALLY DEFERRED,
  FOREIGN KEY(target_kind,target_id) REFERENCES catalog_entity(kind,id) DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE TABLE "genre_link" (
  ordinal INTEGER PRIMARY KEY CHECK(ordinal>=0),
  "genre_id" INTEGER NOT NULL,
  "entity_kind" TEXT NOT NULL,
  "entity_id" INTEGER NOT NULL,
  metadata_json TEXT NOT NULL CHECK(json_valid(metadata_json) AND json_type(metadata_json)='object'),
  FOREIGN KEY("genre_id") REFERENCES "genre"(ordinal) DEFERRABLE INITIALLY DEFERRED,
  FOREIGN KEY(entity_kind,entity_id) REFERENCES catalog_entity(kind,id) DEFERRABLE INITIALLY DEFERRED
) STRICT;

-- Foreign-key child indexes must exist before bulk insertion. Otherwise each
-- later parent insert may scan every previously inserted child row.
CREATE INDEX browse_release_artist ON release(album_artist_id);
CREATE INDEX catalog_fk_release_group ON release(release_group_id);
CREATE INDEX browse_track_file ON track(file_id);
CREATE INDEX catalog_track_release ON track(release_id);
CREATE INDEX catalog_track_recording ON track(recording_id);
CREATE INDEX browse_credit_artist ON credit(artist_id);
CREATE INDEX browse_credit_target ON credit(entity_kind,entity_id);
CREATE INDEX browse_genre_target ON genre_link(entity_kind,entity_id);
CREATE INDEX catalog_genre_link_genre ON genre_link(genre_id);
CREATE INDEX browse_relation_artist ON relation(source_kind,source_id);
CREATE INDEX catalog_relation_target ON relation(target_kind,target_id);
CREATE INDEX catalog_release_label_value ON release_label_ids(value);
CREATE INDEX catalog_release_track_value ON release_track_ids(value);
CREATE INDEX catalog_group_release_value ON release_group_release_ids(value);
CREATE INDEX catalog_recording_track_value ON recording_track_ids(value);
CREATE INDEX catalog_recording_work_value ON recording_work_ids(value);
CREATE INDEX catalog_work_recording_value ON work_recording_ids(value);

CREATE VIEW "catalog_file" AS SELECT 'file' AS kind,t.ordinal,json_set(t.metadata_json,'$.id',t.ordinal,'$.path',t."path",'$.size',t."size",'$.mtime',t."mtime",'$.codec',t."codec",'$.container',t."container",'$.sample_rate',t."sample_rate",'$.bit_depth',t."bit_depth",'$.channels',t."channels",'$.duration_ms',t."duration_ms",'$.bitrate_kbps',t."bitrate_kbps",'$.lossless',json(CASE t."lossless" WHEN 1 THEN 'true' WHEN 0 THEN 'false' ELSE 'null' END),'$.has_embedded_art',json(CASE t."has_embedded_art" WHEN 1 THEN 'true' WHEN 0 THEN 'false' ELSE 'null' END),'$.lyrics_path',t."lyrics_path") AS payload,
  t."path", t."size", t."mtime", t."codec", t."container", t."sample_rate", t."bit_depth", t."channels", t."duration_ms", t."bitrate_kbps", t."lossless", t."has_embedded_art", t."lyrics_path", t.metadata_json FROM "file" t;

CREATE VIEW "catalog_artist" AS SELECT 'artist' AS kind,t.ordinal,CASE WHEN EXISTS(SELECT 1 FROM "artist_aliases" WHERE owner=t.ordinal) THEN json_set(json_set(t.metadata_json,'$.id',t.ordinal,'$.name',t."name",'$.sort_name',t."sort_name",'$.key',t."key",'$.mbid',t."mbid"),'$.aliases',json((SELECT json_group_array(value) FROM (SELECT value FROM "artist_aliases" WHERE owner=t.ordinal ORDER BY position)))) ELSE json_set(t.metadata_json,'$.id',t.ordinal,'$.name',t."name",'$.sort_name',t."sort_name",'$.key',t."key",'$.mbid',t."mbid") END AS payload,
  t."name", t."sort_name", t."key", t."mbid", t.metadata_json FROM "artist" t;

CREATE VIEW "catalog_release" AS SELECT 'release' AS kind,t.ordinal,json_set(json_set(json_set(t.metadata_json,'$.id',t.ordinal,'$.title',t."title",'$.key',t."key",'$.album_artist_id',t."album_artist_id",'$.date',t."date",'$.year',t."year",'$.catalog_number',t."catalog_number",'$.barcode',t."barcode",'$.media',t."media",'$.mbid',t."mbid",'$.release_group_mbid',t."release_group_mbid",'$.release_group_id',t."release_group_id",'$.is_compilation',json(CASE t."is_compilation" WHEN 1 THEN 'true' WHEN 0 THEN 'false' ELSE 'null' END),'$.folder',t."folder",'$.cover_path',t."cover_path"),'$.label_ids',json((SELECT json_group_array(value) FROM (SELECT value FROM "release_label_ids" WHERE owner=t.ordinal ORDER BY position)))),'$.track_ids',json((SELECT json_group_array(value) FROM (SELECT value FROM "release_track_ids" WHERE owner=t.ordinal ORDER BY position)))) AS payload,
  t."title", t."key", t."album_artist_id", t."date", t."year", t."catalog_number", t."barcode", t."media", t."mbid", t."release_group_mbid", t."release_group_id", t."is_compilation", t."folder", t."cover_path", t.metadata_json FROM "release" t;

CREATE VIEW "catalog_release_group" AS SELECT 'release_group' AS kind,t.ordinal,json_set(json_set(t.metadata_json,'$.id',t.ordinal,'$.title',t."title",'$.key',t."key",'$.mbid',t."mbid"),'$.release_ids',json((SELECT json_group_array(value) FROM (SELECT value FROM "release_group_release_ids" WHERE owner=t.ordinal ORDER BY position)))) AS payload,
  t."title", t."key", t."mbid", t.metadata_json FROM "release_group" t;

CREATE VIEW "catalog_track" AS SELECT 'track' AS kind,t.ordinal,json_set(t.metadata_json,'$.id',t.ordinal,'$.file_id',t."file_id",'$.release_id',t."release_id",'$.recording_id',t."recording_id",'$.title',t."title",'$.disc_no',t."disc_no",'$.track_no',t."track_no",'$.duration_ms',t."duration_ms",'$.isrc',t."isrc",'$.mbid',t."mbid") AS payload,
  t."file_id", t."release_id", t."recording_id", t."title", t."disc_no", t."track_no", t."duration_ms", t."isrc", t."mbid", t.metadata_json FROM "track" t;

CREATE VIEW "catalog_recording" AS SELECT 'recording' AS kind,t.ordinal,json_set(json_set(json_set(t.metadata_json,'$.id',t.ordinal,'$.title',t."title",'$.key',t."key",'$.isrc',t."isrc",'$.mbid',t."mbid"),'$.track_ids',json((SELECT json_group_array(value) FROM (SELECT value FROM "recording_track_ids" WHERE owner=t.ordinal ORDER BY position)))),'$.work_ids',json((SELECT json_group_array(value) FROM (SELECT value FROM "recording_work_ids" WHERE owner=t.ordinal ORDER BY position)))) AS payload,
  t."title", t."key", t."isrc", t."mbid", t.metadata_json FROM "recording" t;

CREATE VIEW "catalog_work" AS SELECT 'work' AS kind,t.ordinal,json_set(json_set(t.metadata_json,'$.id',t.ordinal,'$.title',t."title",'$.key',t."key",'$.mbid',t."mbid"),'$.recording_ids',json((SELECT json_group_array(value) FROM (SELECT value FROM "work_recording_ids" WHERE owner=t.ordinal ORDER BY position)))) AS payload,
  t."title", t."key", t."mbid", t.metadata_json FROM "work" t;

CREATE VIEW "catalog_label" AS SELECT 'label' AS kind,t.ordinal,json_set(t.metadata_json,'$.id',t.ordinal,'$.name',t."name",'$.key',t."key",'$.mbid',t."mbid") AS payload,
  t."name", t."key", t."mbid", t.metadata_json FROM "label" t;

CREATE VIEW "catalog_genre" AS SELECT 'genre' AS kind,t.ordinal,json_set(t.metadata_json,'$.id',t.ordinal,'$.name',t."name",'$.key',t."key") AS payload,
  t."name", t."key", t.metadata_json FROM "genre" t;

CREATE VIEW "catalog_credit" AS SELECT 'credit' AS kind,t.ordinal,json_set(t.metadata_json,'$.artist_id',t."artist_id",'$.entity_kind',t."entity_kind",'$.entity_id',t."entity_id",'$.role',t."role",'$.credited_as',t."credited_as",'$.began',t."began",'$.ended',t."ended",'$.order',t."order",'$.source',t."source",'$.source_id',t."source_id") AS payload,
  t."artist_id", t."entity_kind", t."entity_id", t."role", t."credited_as", t."began", t."ended", t."order", t."source", t."source_id", t.metadata_json FROM "credit" t;

CREATE VIEW "catalog_relation" AS SELECT 'relation' AS kind,t.ordinal,json_set(t.metadata_json,'$.source_kind',t."source_kind",'$.source_id',t."source_id",'$.target_kind',t."target_kind",'$.target_id',t."target_id",'$.kind',t."kind",'$.weight',t."weight",'$.source',t."source") AS payload,
  t."source_kind", t."source_id", t."target_kind", t."target_id", t."kind" AS relation_kind, t."weight", t."source", t.metadata_json FROM "relation" t;

CREATE VIEW "catalog_genre_link" AS SELECT 'genre_link' AS kind,t.ordinal,json_set(t.metadata_json,'$.genre_id',t."genre_id",'$.entity_kind',t."entity_kind",'$.entity_id',t."entity_id") AS payload,
  t."genre_id", t."entity_kind", t."entity_id", t.metadata_json FROM "genre_link" t;

CREATE VIEW catalog_row AS
SELECT kind,ordinal,payload FROM catalog_file
UNION ALL
SELECT kind,ordinal,payload FROM catalog_artist
UNION ALL
SELECT kind,ordinal,payload FROM catalog_release
UNION ALL
SELECT kind,ordinal,payload FROM catalog_release_group
UNION ALL
SELECT kind,ordinal,payload FROM catalog_track
UNION ALL
SELECT kind,ordinal,payload FROM catalog_recording
UNION ALL
SELECT kind,ordinal,payload FROM catalog_work
UNION ALL
SELECT kind,ordinal,payload FROM catalog_label
UNION ALL
SELECT kind,ordinal,payload FROM catalog_genre
UNION ALL
SELECT kind,ordinal,payload FROM catalog_credit
UNION ALL
SELECT kind,ordinal,payload FROM catalog_relation
UNION ALL
SELECT kind,ordinal,payload FROM catalog_genre_link;

CREATE TRIGGER store_file INSTEAD OF INSERT ON catalog_row WHEN NEW.kind='file' BEGIN
  INSERT INTO "file"(ordinal,"path","size","mtime","codec","container","sample_rate","bit_depth","channels","duration_ms","bitrate_kbps","lossless","has_embedded_art","lyrics_path",metadata_json) VALUES(NEW.ordinal,json_extract(NEW.payload,'$.path'),json_extract(NEW.payload,'$.size'),json_extract(NEW.payload,'$.mtime'),json_extract(NEW.payload,'$.codec'),json_extract(NEW.payload,'$.container'),json_extract(NEW.payload,'$.sample_rate'),json_extract(NEW.payload,'$.bit_depth'),json_extract(NEW.payload,'$.channels'),json_extract(NEW.payload,'$.duration_ms'),json_extract(NEW.payload,'$.bitrate_kbps'),json_extract(NEW.payload,'$.lossless'),json_extract(NEW.payload,'$.has_embedded_art'),json_extract(NEW.payload,'$.lyrics_path'),json_remove(NEW.payload,'$.path','$.size','$.mtime','$.codec','$.container','$.sample_rate','$.bit_depth','$.channels','$.duration_ms','$.bitrate_kbps','$.lossless','$.has_embedded_art','$.lyrics_path','$.id'));
END;

CREATE TRIGGER store_artist INSTEAD OF INSERT ON catalog_row WHEN NEW.kind='artist' BEGIN
  INSERT INTO catalog_entity VALUES('artist',NEW.ordinal);
  INSERT INTO "artist"(ordinal,"name","sort_name","key","mbid",metadata_json) VALUES(NEW.ordinal,json_extract(NEW.payload,'$.name'),json_extract(NEW.payload,'$.sort_name'),json_extract(NEW.payload,'$.key'),json_extract(NEW.payload,'$.mbid'),json_remove(NEW.payload,'$.name','$.sort_name','$.key','$.mbid','$.aliases','$.id'));
  INSERT INTO "artist_aliases" SELECT NEW.ordinal,CAST(key AS INTEGER),value FROM json_each(NEW.payload,'$.aliases');
END;

CREATE TRIGGER store_release INSTEAD OF INSERT ON catalog_row WHEN NEW.kind='release' BEGIN
  INSERT INTO catalog_entity VALUES('release',NEW.ordinal);
  INSERT INTO "release"(ordinal,"title","key","album_artist_id","date","year","catalog_number","barcode","media","mbid","release_group_mbid","release_group_id","is_compilation","folder","cover_path",metadata_json) VALUES(NEW.ordinal,json_extract(NEW.payload,'$.title'),json_extract(NEW.payload,'$.key'),json_extract(NEW.payload,'$.album_artist_id'),json_extract(NEW.payload,'$.date'),json_extract(NEW.payload,'$.year'),json_extract(NEW.payload,'$.catalog_number'),json_extract(NEW.payload,'$.barcode'),json_extract(NEW.payload,'$.media'),json_extract(NEW.payload,'$.mbid'),json_extract(NEW.payload,'$.release_group_mbid'),json_extract(NEW.payload,'$.release_group_id'),json_extract(NEW.payload,'$.is_compilation'),json_extract(NEW.payload,'$.folder'),json_extract(NEW.payload,'$.cover_path'),json_remove(NEW.payload,'$.title','$.key','$.album_artist_id','$.date','$.year','$.catalog_number','$.barcode','$.media','$.mbid','$.release_group_mbid','$.release_group_id','$.is_compilation','$.folder','$.cover_path','$.label_ids','$.track_ids','$.id'));
  INSERT INTO "release_label_ids" SELECT NEW.ordinal,CAST(key AS INTEGER),value FROM json_each(NEW.payload,'$.label_ids');
  INSERT INTO "release_track_ids" SELECT NEW.ordinal,CAST(key AS INTEGER),value FROM json_each(NEW.payload,'$.track_ids');
END;

CREATE TRIGGER store_release_group INSTEAD OF INSERT ON catalog_row WHEN NEW.kind='release_group' BEGIN
  INSERT INTO catalog_entity VALUES('release_group',NEW.ordinal);
  INSERT INTO "release_group"(ordinal,"title","key","mbid",metadata_json) VALUES(NEW.ordinal,json_extract(NEW.payload,'$.title'),json_extract(NEW.payload,'$.key'),json_extract(NEW.payload,'$.mbid'),json_remove(NEW.payload,'$.title','$.key','$.mbid','$.release_ids','$.id'));
  INSERT INTO "release_group_release_ids" SELECT NEW.ordinal,CAST(key AS INTEGER),value FROM json_each(NEW.payload,'$.release_ids');
END;

CREATE TRIGGER store_track INSTEAD OF INSERT ON catalog_row WHEN NEW.kind='track' BEGIN
  INSERT INTO catalog_entity VALUES('track',NEW.ordinal);
  INSERT INTO "track"(ordinal,"file_id","release_id","recording_id","title","disc_no","track_no","duration_ms","isrc","mbid",metadata_json) VALUES(NEW.ordinal,json_extract(NEW.payload,'$.file_id'),json_extract(NEW.payload,'$.release_id'),json_extract(NEW.payload,'$.recording_id'),json_extract(NEW.payload,'$.title'),json_extract(NEW.payload,'$.disc_no'),json_extract(NEW.payload,'$.track_no'),json_extract(NEW.payload,'$.duration_ms'),json_extract(NEW.payload,'$.isrc'),json_extract(NEW.payload,'$.mbid'),json_remove(NEW.payload,'$.file_id','$.release_id','$.recording_id','$.title','$.disc_no','$.track_no','$.duration_ms','$.isrc','$.mbid','$.id'));
END;

CREATE TRIGGER store_recording INSTEAD OF INSERT ON catalog_row WHEN NEW.kind='recording' BEGIN
  INSERT INTO catalog_entity VALUES('recording',NEW.ordinal);
  INSERT INTO "recording"(ordinal,"title","key","isrc","mbid",metadata_json) VALUES(NEW.ordinal,json_extract(NEW.payload,'$.title'),json_extract(NEW.payload,'$.key'),json_extract(NEW.payload,'$.isrc'),json_extract(NEW.payload,'$.mbid'),json_remove(NEW.payload,'$.title','$.key','$.isrc','$.mbid','$.track_ids','$.work_ids','$.id'));
  INSERT INTO "recording_track_ids" SELECT NEW.ordinal,CAST(key AS INTEGER),value FROM json_each(NEW.payload,'$.track_ids');
  INSERT INTO "recording_work_ids" SELECT NEW.ordinal,CAST(key AS INTEGER),value FROM json_each(NEW.payload,'$.work_ids');
END;

CREATE TRIGGER store_work INSTEAD OF INSERT ON catalog_row WHEN NEW.kind='work' BEGIN
  INSERT INTO catalog_entity VALUES('work',NEW.ordinal);
  INSERT INTO "work"(ordinal,"title","key","mbid",metadata_json) VALUES(NEW.ordinal,json_extract(NEW.payload,'$.title'),json_extract(NEW.payload,'$.key'),json_extract(NEW.payload,'$.mbid'),json_remove(NEW.payload,'$.title','$.key','$.mbid','$.recording_ids','$.id'));
  INSERT INTO "work_recording_ids" SELECT NEW.ordinal,CAST(key AS INTEGER),value FROM json_each(NEW.payload,'$.recording_ids');
END;

CREATE TRIGGER store_label INSTEAD OF INSERT ON catalog_row WHEN NEW.kind='label' BEGIN
  INSERT INTO catalog_entity VALUES('label',NEW.ordinal);
  INSERT INTO "label"(ordinal,"name","key","mbid",metadata_json) VALUES(NEW.ordinal,json_extract(NEW.payload,'$.name'),json_extract(NEW.payload,'$.key'),json_extract(NEW.payload,'$.mbid'),json_remove(NEW.payload,'$.name','$.key','$.mbid','$.id'));
END;

CREATE TRIGGER store_genre INSTEAD OF INSERT ON catalog_row WHEN NEW.kind='genre' BEGIN
  INSERT INTO catalog_entity VALUES('genre',NEW.ordinal);
  INSERT INTO "genre"(ordinal,"name","key",metadata_json) VALUES(NEW.ordinal,json_extract(NEW.payload,'$.name'),json_extract(NEW.payload,'$.key'),json_remove(NEW.payload,'$.name','$.key','$.id'));
END;

CREATE TRIGGER store_credit INSTEAD OF INSERT ON catalog_row WHEN NEW.kind='credit' BEGIN
  INSERT INTO "credit"(ordinal,"artist_id","entity_kind","entity_id","role","credited_as","began","ended","order","source","source_id",metadata_json) VALUES(NEW.ordinal,json_extract(NEW.payload,'$.artist_id'),json_extract(NEW.payload,'$.entity_kind'),json_extract(NEW.payload,'$.entity_id'),json_extract(NEW.payload,'$.role'),json_extract(NEW.payload,'$.credited_as'),json_extract(NEW.payload,'$.began'),json_extract(NEW.payload,'$.ended'),json_extract(NEW.payload,'$.order'),json_extract(NEW.payload,'$.source'),json_extract(NEW.payload,'$.source_id'),json_remove(NEW.payload,'$.artist_id','$.entity_kind','$.entity_id','$.role','$.credited_as','$.began','$.ended','$.order','$.source','$.source_id'));
END;

CREATE TRIGGER store_relation INSTEAD OF INSERT ON catalog_row WHEN NEW.kind='relation' BEGIN
  INSERT INTO "relation"(ordinal,"source_kind","source_id","target_kind","target_id","kind","weight","source",metadata_json) VALUES(NEW.ordinal,json_extract(NEW.payload,'$.source_kind'),json_extract(NEW.payload,'$.source_id'),json_extract(NEW.payload,'$.target_kind'),json_extract(NEW.payload,'$.target_id'),json_extract(NEW.payload,'$.kind'),json_extract(NEW.payload,'$.weight'),json_extract(NEW.payload,'$.source'),json_remove(NEW.payload,'$.source_kind','$.source_id','$.target_kind','$.target_id','$.kind','$.weight','$.source'));
END;

CREATE TRIGGER store_genre_link INSTEAD OF INSERT ON catalog_row WHEN NEW.kind='genre_link' BEGIN
  INSERT INTO "genre_link"(ordinal,"genre_id","entity_kind","entity_id",metadata_json) VALUES(NEW.ordinal,json_extract(NEW.payload,'$.genre_id'),json_extract(NEW.payload,'$.entity_kind'),json_extract(NEW.payload,'$.entity_id'),json_remove(NEW.payload,'$.genre_id','$.entity_kind','$.entity_id'));
END;

CREATE TRIGGER store_unknown INSTEAD OF INSERT ON catalog_row WHEN NEW.kind NOT IN ('file','artist','release','release_group','track','recording','work','label','genre','credit','relation','genre_link') BEGIN SELECT RAISE(ABORT,'unknown catalogue row kind'); END;
