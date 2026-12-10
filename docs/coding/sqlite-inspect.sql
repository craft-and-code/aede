-- Read-only inspection queries for DB Browser for SQLite.
-- Select and run one statement at a time. Version 2 is required for typed tables.
PRAGMA user_version;

-- Expected result: ok.
PRAGMA quick_check;

-- Expected result: no rows.
PRAGMA foreign_key_check;

SELECT 'artists' AS entity, count(*) AS rows FROM artist
UNION ALL SELECT 'editions', count(*) FROM "release"
UNION ALL SELECT 'tracks', count(*) FROM track
UNION ALL SELECT 'files', count(*) FROM file;

SELECT a.name AS album_artist, r.title AS album,
       t.disc_no AS disc, t.track_no AS number, t.title AS track
FROM track t
LEFT JOIN "release" r ON r.ordinal = t.release_id
LEFT JOIN artist a ON a.ordinal = r.album_artist_id
ORDER BY a.name, r.title, t.disc_no, t.track_no, t.ordinal
LIMIT 100;

-- Variable file tags remain JSON. Personal notes/favourites are in user.json.
SELECT ordinal, path, json_extract(metadata_json, '$.tags') AS tags
FROM file
ORDER BY ordinal
LIMIT 20;
