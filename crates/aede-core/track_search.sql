-- Derived search data can be installed independently of the catalogue graph.
CREATE TABLE IF NOT EXISTS track_text (id INTEGER PRIMARY KEY, searchable TEXT NOT NULL);
CREATE VIRTUAL TABLE IF NOT EXISTS track_search USING fts5(
    searchable, content='track_text', content_rowid='id', tokenize='trigram'
);
