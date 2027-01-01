-- The `generated_at` of the last catalog.json and world/index.json, which
-- share it. Clients refuse a release older than the one they hold, so every
-- release takes a later timestamp than all before it, even when the clock
-- steps back. It is reserved before the files go out: a failed release skips
-- a timestamp and never shares one with its successor.

CREATE TABLE release_stamp (
    id                SMALLINT    PRIMARY KEY CHECK (id = 1),
    last_generated_at TIMESTAMPTZ NOT NULL
);
