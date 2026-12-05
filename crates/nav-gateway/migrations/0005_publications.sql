-- What each successful publish of a station produced. One row per publish;
-- the newest row per station is the live one.

CREATE TABLE publications (
    station_id        TEXT             NOT NULL REFERENCES stations (id) ON DELETE CASCADE,
    published_at      TIMESTAMPTZ      NOT NULL,
    actor             TEXT             NOT NULL,
    package_sha256    TEXT             NOT NULL CHECK (package_sha256 ~ '^[0-9a-f]{64}$'),
    alignment_version INTEGER          NOT NULL,
    alignment_rms_m   DOUBLE PRECISION NOT NULL CHECK (alignment_rms_m < 1.0),
    directory_sha256  TEXT             NOT NULL,
    -- Counts, upstream freshness, the snap audit and ingest warnings.
    report            JSONB            NOT NULL,
    PRIMARY KEY (station_id, published_at),
    FOREIGN KEY (station_id, alignment_version) REFERENCES helmert_alignments (station_id, version)
);
