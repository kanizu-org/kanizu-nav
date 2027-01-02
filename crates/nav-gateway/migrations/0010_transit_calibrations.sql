-- Every transit-calibration.v1 an operator uploaded, and what became of it.
-- It belongs to one package, by the SHA-256 of its bytes. A survey may correct
-- it for that same package, always under a higher calibration_seq, so the seq
-- clients hold never goes backwards.
--
-- staged      uploaded and checked, waiting for review
-- published   the one clients get for this package; at most one
-- withdrawn   published last, and then taken back
-- superseded  a later seq was published, so this one never can be again

CREATE TABLE transit_calibrations (
    station_id      TEXT        NOT NULL REFERENCES stations (id) ON DELETE CASCADE,
    package_sha256  TEXT        NOT NULL CHECK (package_sha256 ~ '^[0-9a-f]{64}$'),
    -- At most 2^53 - 1: a browser has to read it exactly to check the signature.
    calibration_seq BIGINT      NOT NULL CHECK (calibration_seq BETWEEN 0 AND 9007199254740991),
    status          TEXT        NOT NULL CHECK (status IN ('staged', 'published', 'withdrawn', 'superseded')),
    -- The canonical JSON that is signed, byte for byte: TEXT, because JSONB would not keep it.
    document        TEXT        NOT NULL,
    uploaded_at     TIMESTAMPTZ NOT NULL,
    uploaded_by     TEXT        NOT NULL,
    -- Both are release times, as in publications.
    published_at    TIMESTAMPTZ,
    published_by    TEXT,
    withdrawn_at    TIMESTAMPTZ,
    withdrawn_by    TEXT,
    PRIMARY KEY (station_id, package_sha256, calibration_seq),
    CHECK ((published_at IS NULL) = (published_by IS NULL)),
    CHECK ((withdrawn_at IS NULL) = (withdrawn_by IS NULL)),
    CHECK (status NOT IN ('published', 'withdrawn') OR published_at IS NOT NULL),
    CHECK ((status <> 'published' OR withdrawn_at IS NULL) AND (status <> 'withdrawn' OR withdrawn_at IS NOT NULL))
);

CREATE UNIQUE INDEX transit_calibrations_one_published ON transit_calibrations (station_id, package_sha256) WHERE status = 'published';
