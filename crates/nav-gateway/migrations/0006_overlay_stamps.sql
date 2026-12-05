-- The `(generated_at, overlay_seq)` of the last overlay.json published per
-- station. Clients drop any overlay whose seq is not above the one they hold,
-- so a gateway restarted on an empty object store must continue from here,
-- never from seq 1. Writes keep the larger of the stored and new value.

CREATE TABLE overlay_stamps (
    station_id        TEXT        PRIMARY KEY REFERENCES stations (id) ON DELETE CASCADE,
    last_generated_at TIMESTAMPTZ NOT NULL,
    last_overlay_seq  BIGINT      NOT NULL CHECK (last_overlay_seq >= 1)
);
