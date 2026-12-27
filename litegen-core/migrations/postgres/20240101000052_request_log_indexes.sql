-- Indexes for an org's newest requests and its stats, and on `app_id`, by
-- which Postgres checks, for each app deleted, that no row still names it (a
-- scan of the whole table without one). Writes to `request_logs` wait until
-- both are built (051's header).
CREATE INDEX IF NOT EXISTS idx_request_logs_org_created ON request_logs(org_id, created_at);
CREATE INDEX IF NOT EXISTS idx_request_logs_app ON request_logs(app_id);
