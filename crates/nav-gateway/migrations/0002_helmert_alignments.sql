-- Per-station 2D Helmert alignments, one row per saved version.
--
-- The RMS gate of ADR-04 is enforced three times: by the solver before a
-- save, by the publish pipeline (which re-solves from control_points), and
-- here, so that no code path and no manual INSERT can store an alignment
-- that fails it.

CREATE TABLE helmert_alignments (
    station_id     TEXT             NOT NULL REFERENCES stations (id) ON DELETE CASCADE,
    version        INTEGER          NOT NULL CHECK (version >= 1),
    control_points JSONB            NOT NULL,
    tx_m           DOUBLE PRECISION NOT NULL,
    ty_m           DOUBLE PRECISION NOT NULL,
    scale          DOUBLE PRECISION NOT NULL CHECK (scale > 0),
    rotation_rad   DOUBLE PRECISION NOT NULL,
    rms_m          DOUBLE PRECISION NOT NULL CHECK (rms_m >= 0 AND rms_m < 1.0),
    max_residual_m DOUBLE PRECISION NOT NULL CHECK (max_residual_m >= 0),
    saved_at       TIMESTAMPTZ      NOT NULL,
    saved_by       TEXT             NOT NULL,
    PRIMARY KEY (station_id, version)
);
