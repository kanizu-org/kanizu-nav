-- SQLite mirror of `migrations/*.sql`, for zero-infrastructure local runs.
-- Same tables and columns; timestamps are Unix milliseconds and JSON is text.
-- `repo::tests::sqlite_schema_mirrors_the_postgres_migrations` fails when
-- the two drift apart.

CREATE TABLE IF NOT EXISTS stations (
    id            TEXT    PRIMARY KEY,
    name_ja       TEXT    NOT NULL,
    name_en       TEXT    NOT NULL,
    floor_map     TEXT    NOT NULL DEFAULT '{}',
    fare_zone_map TEXT    NOT NULL DEFAULT '{}',
    package       TEXT,
    created_at    INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS upstream_snapshots (
    station_id    TEXT    PRIMARY KEY REFERENCES stations (id) ON DELETE CASCADE,
    provider      TEXT    NOT NULL,
    fetched_at    INTEGER NOT NULL,
    operations_at INTEGER NOT NULL,
    data          TEXT    NOT NULL
);

CREATE TABLE IF NOT EXISTS helmert_alignments (
    station_id     TEXT    NOT NULL REFERENCES stations (id) ON DELETE CASCADE,
    version        INTEGER NOT NULL CHECK (version >= 1),
    control_points TEXT    NOT NULL,
    tx_m           REAL    NOT NULL,
    ty_m           REAL    NOT NULL,
    scale          REAL    NOT NULL CHECK (scale > 0),
    rotation_rad   REAL    NOT NULL,
    rms_m          REAL    NOT NULL CHECK (rms_m >= 0 AND rms_m < 1.0),
    max_residual_m REAL    NOT NULL CHECK (max_residual_m >= 0),
    saved_at       INTEGER NOT NULL,
    saved_by       TEXT    NOT NULL,
    PRIMARY KEY (station_id, version)
);

CREATE TABLE IF NOT EXISTS emergency_overrides (
    id         TEXT    PRIMARY KEY,
    station_id TEXT    NOT NULL REFERENCES stations (id) ON DELETE CASCADE,
    kind       TEXT    NOT NULL CHECK (kind IN ('outage', 'direction', 'congestion')),
    target_id  TEXT    NOT NULL,
    payload    TEXT    NOT NULL,
    reason     TEXT    NOT NULL,
    actor      TEXT    NOT NULL,
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    cleared_at INTEGER,
    cleared_by TEXT,
    CHECK (expires_at > created_at),
    CHECK ((cleared_at IS NULL) = (cleared_by IS NULL))
);

CREATE TABLE IF NOT EXISTS audit_log (
    seq        INTEGER PRIMARY KEY CHECK (seq >= 1),
    at         INTEGER NOT NULL,
    actor      TEXT    NOT NULL,
    action     TEXT    NOT NULL,
    station_id TEXT,
    detail     TEXT    NOT NULL,
    prev_hash  TEXT    NOT NULL,
    hash       TEXT    NOT NULL UNIQUE
);

-- Append-only, as in PostgreSQL. SQLite needs a third trigger: `INSERT OR
-- REPLACE` removes the row it collides with without firing a DELETE trigger
-- (unless `recursive_triggers` is on, which is a per-connection setting and
-- so no defence at all), so a colliding insert is refused before it gets
-- that far.
CREATE TRIGGER IF NOT EXISTS audit_log_no_update BEFORE UPDATE ON audit_log
BEGIN
    SELECT RAISE(ABORT, 'audit_log is append-only');
END;

CREATE TRIGGER IF NOT EXISTS audit_log_no_delete BEFORE DELETE ON audit_log
BEGIN
    SELECT RAISE(ABORT, 'audit_log is append-only');
END;

CREATE TRIGGER IF NOT EXISTS audit_log_no_replace BEFORE INSERT ON audit_log
WHEN EXISTS (SELECT 1 FROM audit_log WHERE seq = NEW.seq OR hash = NEW.hash)
BEGIN
    SELECT RAISE(ABORT, 'audit_log is append-only');
END;

CREATE TABLE IF NOT EXISTS publications (
    station_id        TEXT    NOT NULL REFERENCES stations (id) ON DELETE CASCADE,
    published_at      INTEGER NOT NULL,
    actor             TEXT    NOT NULL,
    package_sha256    TEXT    NOT NULL,
    alignment_version INTEGER NOT NULL,
    alignment_rms_m   REAL    NOT NULL CHECK (alignment_rms_m < 1.0),
    directory_sha256  TEXT    NOT NULL,
    report            TEXT    NOT NULL,
    PRIMARY KEY (station_id, published_at)
);

CREATE TABLE IF NOT EXISTS overlay_stamps (
    station_id        TEXT    PRIMARY KEY REFERENCES stations (id) ON DELETE CASCADE,
    last_generated_at INTEGER NOT NULL,
    last_overlay_seq  INTEGER NOT NULL CHECK (last_overlay_seq >= 1)
);

CREATE TABLE IF NOT EXISTS release_stamp (
    id                INTEGER PRIMARY KEY CHECK (id = 1),
    last_generated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS published_directories (
    station_id TEXT PRIMARY KEY REFERENCES stations (id) ON DELETE CASCADE,
    body       TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS transit_stamps (
    railway           TEXT    PRIMARY KEY,
    last_live_seq     INTEGER NOT NULL CHECK (last_live_seq >= 1),
    last_generated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS transit_owner (
    id    INTEGER PRIMARY KEY CHECK (id = 1),
    epoch INTEGER NOT NULL CHECK (epoch >= 1),
    feed  TEXT    NOT NULL
);

CREATE TABLE IF NOT EXISTS transit_ledgers (
    railway TEXT PRIMARY KEY,
    ledger  TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS transit_calibrations (
    station_id      TEXT    NOT NULL REFERENCES stations (id) ON DELETE CASCADE,
    package_sha256  TEXT    NOT NULL,
    calibration_seq INTEGER NOT NULL CHECK (calibration_seq BETWEEN 0 AND 9007199254740991),
    status          TEXT    NOT NULL CHECK (status IN ('staged', 'published', 'withdrawn', 'superseded')),
    document        TEXT    NOT NULL,
    uploaded_at     INTEGER NOT NULL,
    uploaded_by     TEXT    NOT NULL,
    published_at    INTEGER,
    published_by    TEXT,
    withdrawn_at    INTEGER,
    withdrawn_by    TEXT,
    PRIMARY KEY (station_id, package_sha256, calibration_seq),
    CHECK ((published_at IS NULL) = (published_by IS NULL)),
    CHECK ((withdrawn_at IS NULL) = (withdrawn_by IS NULL)),
    CHECK (status NOT IN ('published', 'withdrawn') OR published_at IS NOT NULL),
    CHECK ((status <> 'published' OR withdrawn_at IS NULL) AND (status <> 'withdrawn' OR withdrawn_at IS NOT NULL))
);

CREATE UNIQUE INDEX IF NOT EXISTS transit_calibrations_one_published ON transit_calibrations (station_id, package_sha256) WHERE status = 'published';
