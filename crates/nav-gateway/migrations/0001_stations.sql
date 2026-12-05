-- Stations the gateway rolls out, and the package each one currently serves.
--
-- No upstream endpoint or caller id is stored here or in any other table:
-- those are runtime configuration of the gateway process (ADR-04).

CREATE TABLE stations (
    id            TEXT        PRIMARY KEY CHECK (id ~ '^[a-z0-9][a-z0-9-]{0,62}$'),
    name_ja       TEXT        NOT NULL,
    name_en       TEXT        NOT NULL,
    -- Upstream floor code -> manifest.floors[].level_id.
    floor_map     JSONB       NOT NULL DEFAULT '{}'::jsonb,
    -- Upstream operator fare flag -> the package's fare_zone_id.
    fare_zone_map JSONB       NOT NULL DEFAULT '{}'::jsonb,
    -- { sha256, content_hash, size_bytes, schema_version, anchor, bounds, ... }; NULL until a package is ingested.
    package       JSONB,
    created_at    TIMESTAMPTZ NOT NULL,
    updated_at    TIMESTAMPTZ NOT NULL
);

-- The last successful upstream fetch per station. The publish pipeline falls
-- back to this row whenever the upstream is down.
CREATE TABLE upstream_snapshots (
    station_id    TEXT        PRIMARY KEY REFERENCES stations (id) ON DELETE CASCADE,
    provider      TEXT        NOT NULL,
    fetched_at    TIMESTAMPTZ NOT NULL,
    operations_at TIMESTAMPTZ NOT NULL,
    data          JSONB       NOT NULL
);
