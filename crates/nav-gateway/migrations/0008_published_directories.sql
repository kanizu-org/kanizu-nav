-- The directory.json of each station's last publication, byte for byte: TEXT,
-- because JSONB would not keep the bytes that publications.directory_sha256
-- names. It is built from upstream data that may be gone by the time a release
-- interrupted between the commit and the object store has to be finished.

CREATE TABLE published_directories (
    station_id TEXT PRIMARY KEY REFERENCES stations (id) ON DELETE CASCADE,
    body       TEXT NOT NULL
);
