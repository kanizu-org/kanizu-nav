-- Publish and override audit log: append-only and hash-chained.
--
-- hash = SHA-256(prev_hash || canonical JSON of the row), so altering or
-- removing any row invalidates every row after it. The triggers below make
-- the table append-only for every role, the application's included; the
-- chain makes tampering by a superuser evident after the fact.

CREATE TABLE audit_log (
    seq        BIGINT      PRIMARY KEY CHECK (seq >= 1),
    at         TIMESTAMPTZ NOT NULL,
    actor      TEXT        NOT NULL,
    action     TEXT        NOT NULL,
    station_id TEXT,
    detail     JSONB       NOT NULL,
    prev_hash  TEXT        NOT NULL,
    hash       TEXT        NOT NULL UNIQUE
);

CREATE INDEX audit_log_station ON audit_log (station_id, seq DESC);

CREATE FUNCTION audit_log_is_append_only() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'audit_log is append-only';
END;
$$;

CREATE TRIGGER audit_log_no_update BEFORE UPDATE ON audit_log
    FOR EACH ROW EXECUTE FUNCTION audit_log_is_append_only();
CREATE TRIGGER audit_log_no_delete BEFORE DELETE ON audit_log
    FOR EACH ROW EXECUTE FUNCTION audit_log_is_append_only();
CREATE TRIGGER audit_log_no_truncate BEFORE TRUNCATE ON audit_log
    FOR EACH STATEMENT EXECUTE FUNCTION audit_log_is_append_only();
