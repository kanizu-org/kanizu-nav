-- Emergency ops overrides: outages, escalator direction flips, crowding.
--
-- An override is never deleted. Clearing one stamps cleared_at / cleared_by,
-- so the table is a complete record of what riders were told and when.

CREATE TABLE emergency_overrides (
    id         TEXT        PRIMARY KEY,
    station_id TEXT        NOT NULL REFERENCES stations (id) ON DELETE CASCADE,
    kind       TEXT        NOT NULL CHECK (kind IN ('outage', 'direction', 'congestion')),
    -- edges[].asset_id for outage and direction, level_id for congestion.
    target_id  TEXT        NOT NULL,
    -- The kind-specific fields: { status } | { direction } | { multiplier }.
    payload    JSONB       NOT NULL,
    reason     TEXT        NOT NULL,
    actor      TEXT        NOT NULL,
    created_at TIMESTAMPTZ NOT NULL,
    expires_at TIMESTAMPTZ NOT NULL,
    cleared_at TIMESTAMPTZ,
    cleared_by TEXT,
    CHECK (expires_at > created_at),
    CHECK ((cleared_at IS NULL) = (cleared_by IS NULL))
);

CREATE INDEX emergency_overrides_active ON emergency_overrides (station_id, expires_at) WHERE cleared_at IS NULL;
