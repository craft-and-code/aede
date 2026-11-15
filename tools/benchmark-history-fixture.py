#!/usr/bin/env python3
"""Build an isolated one-million-track SQLite fixture for the history writer.

Only the source and album graph and its lookup indexes enter this measurement.
The other browse indexes and FTS content are omitted.
"""
from pathlib import Path
from contextlib import closing
import json
import os
import sqlite3
import stat
import sys
import time
import wave

if len(sys.argv) != 2:
    raise SystemExit("usage: benchmark-history-fixture.py <disposable directory containing selected.wav>")
root = Path(sys.argv[1]).resolve(strict=True)
count = 1_000_000
wav = root / "selected.wav"
metadata = wav.lstat()
if not stat.S_ISREG(metadata.st_mode):
    raise SystemExit("selected.wav must be a regular file")
with wave.open(str(wav), "rb") as source:
    properties = (
        source.getnchannels(),
        source.getsampwidth(),
        source.getframerate(),
        source.getnframes(),
    )
    if properties != (1, 2, 8000, 8000):
        raise SystemExit("fixture requires a one-second mono 8 kHz, 16-bit selected.wav")
catalog = root / "catalog.sqlite3"
# Exclusive creation refuses a previous output or symlink. The hidden staging
# file is published after SQLite commits so a benchmark cannot see half a fixture.
if catalog.exists() or catalog.is_symlink():
    raise SystemExit("fixture already published")
staging = root / ".benchmark-history.sqlite3"
with staging.open("xb"):
    pass
with closing(sqlite3.connect(staging)) as db, db:
    db.executescript("""
        PRAGMA application_id=0x41454445;
        PRAGMA user_version=1;
        CREATE TABLE catalog_header (
          singleton INTEGER PRIMARY KEY CHECK(singleton=1), payload TEXT NOT NULL,
          revision INTEGER NOT NULL, scanned_at INTEGER NOT NULL, track_count INTEGER NOT NULL
        );
        CREATE TABLE catalog_row (
          kind TEXT NOT NULL, ordinal INTEGER NOT NULL, payload TEXT NOT NULL,
          PRIMARY KEY (kind,ordinal)
        ) WITHOUT ROWID;
        CREATE TABLE track_text (id INTEGER PRIMARY KEY, searchable TEXT NOT NULL);
        CREATE TEMP TABLE ids(id INTEGER PRIMARY KEY);
        INSERT INTO ids WITH RECURSIVE n(i) AS (VALUES(0) UNION ALL
          SELECT i+1 FROM n WHERE i<999999) SELECT i FROM n;
    """)
    db.execute("INSERT INTO catalog_header VALUES(1,?,?,1700000000,?)", (
        json.dumps({"format_version":3,"scanned_at":1700000000,"relation_rules":5,"roots":["/aede-benchmark"],"excluded":[]}),
        time.time_ns(), count
    ))
    db.execute("""
      INSERT INTO catalog_row
      SELECT 'file', id, json_object('id',id,'path',
        CASE id WHEN 0 THEN ? ELSE printf('/aede-benchmark/Album %06d/Track %07d.flac',id/12,id) END,
        'size', CASE id WHEN 0 THEN ? ELSE 24000000 END,
        'mtime', CASE id WHEN 0 THEN ? ELSE 1700000000 END,
        'mtime_subseconds', CASE id WHEN 0 THEN ? ELSE 0 END,
        'codec',CASE id WHEN 0 THEN 'pcm' ELSE 'flac' END,
        'container', CASE id WHEN 0 THEN 'wav' ELSE 'flac' END,
        'sample_rate', CASE id WHEN 0 THEN 8000 ELSE 44100 END,
        'bit_depth',16,'channels',CASE id WHEN 0 THEN 1 ELSE 2 END,
        'duration_ms',CASE id WHEN 0 THEN 1000 ELSE 240000 END,
        'lossless',json('true'),'tags',json_object(
          'artist',json_array(printf('Artist %05d',id/120)),
          'album',json_array(printf('Album %06d',id/12)),
          'title',json_array(printf('Track %07d',id)))) FROM ids;
    """, (str(wav), metadata.st_size, metadata.st_mtime_ns // 10**9, metadata.st_mtime_ns % 10**9))
    db.executescript("""
      INSERT INTO catalog_row
      SELECT 'artist',id/120,json_object('id',id/120,
        'name',printf('Artist %05d',id/120),'sort_name',printf('Artist %05d',id/120),
        'key',printf('artist %05d',id/120)) FROM ids WHERE id%120=0;
      INSERT INTO catalog_row
      SELECT 'release',id/12,json_object('id',id/12,'title',printf('Album %06d',id/12),
        'key',printf('album %06d',id/12),'folder',printf('/aede-benchmark/Album %06d',id/12),
        'album_artist_id',id/120,
        'track_ids',json((SELECT json_group_array(i.id) FROM ids i WHERE i.id BETWEEN ids.id AND ids.id+11)))
        FROM ids WHERE id%12=0;
      INSERT INTO catalog_row
      SELECT 'recording',id,json_object('id',id,'title',printf('Track %07d',id),
        'key',printf('track %07d',id),'track_ids',json_array(id),'work_ids',json_array()) FROM ids;
      INSERT INTO catalog_row
      SELECT 'track',id,json_object('id',id,'file_id',id,'release_id',id/12,'recording_id',id,
        'title',printf('Track %07d',id),'disc_no',1,'track_no',id%12+1,
        'duration_ms',CASE id WHEN 0 THEN 1000 ELSE 240000 END) FROM ids;
      INSERT INTO catalog_row
      SELECT 'relation',id,json_object('kind','placement_of','source','tags','source_id',id,
        'source_kind','track','target_id',id,'target_kind','recording','weight',1) FROM ids;
      CREATE INDEX browse_file_path ON catalog_row(json_extract(payload,'$.path')) WHERE kind='file';
      CREATE INDEX browse_track_file ON catalog_row(json_extract(payload,'$.file_id')) WHERE kind='track';
      CREATE INDEX browse_release_artist ON catalog_row(json_extract(payload,'$.album_artist_id')) WHERE kind='release';
      CREATE INDEX browse_release_folder ON catalog_row(json_extract(payload,'$.folder')) WHERE kind='release';
    """)
os.link(staging, catalog)
staging.unlink()
print(f"tracks={count} bytes={catalog.stat().st_size}")
