-- The `(generated_at, live_seq)` of the last transit-live.v1 document handed
-- out per railway. Clients drop a document whose seq is not above the one
-- they hold, so a restarted gateway must continue from here. The next pair is
-- recorded in one atomic upsert before the bytes go out: a failed write skips
-- a number and never shares one with its successor. `railway` is the ODPT
-- identifier, and no row is deleted when a feed is switched off: it may return.

CREATE TABLE transit_stamps (
    railway           TEXT        PRIMARY KEY,
    last_live_seq     BIGINT      NOT NULL CHECK (last_live_seq >= 1),
    last_generated_at TIMESTAMPTZ NOT NULL
);

-- `Repository::advance_live_stamp`, where $2 and $3 are the stamp that would
-- follow the document in the object store ($2 = 1 without one):
--
--   INSERT INTO transit_stamps (railway, last_live_seq, last_generated_at) VALUES ($1, $2, $3)
--   ON CONFLICT (railway) DO UPDATE SET
--       last_live_seq     = GREATEST(transit_stamps.last_live_seq + 1, excluded.last_live_seq),
--       last_generated_at = GREATEST(transit_stamps.last_generated_at + INTERVAL '1 millisecond', excluded.last_generated_at)
--   RETURNING last_generated_at, last_live_seq;
