-- What a large request log adds up to is read from an index alone: how many requests a filter of the Logs page finds,
-- the Overview's statistics and the spend reports, of an application and of an organization. Every request of theirs was
-- looked up in the table for it, half a second for 200,000 of them; now it is 20 to 50 ms, and so is a page of what is
-- rare among them. So these hold the columns that are counted, summed and narrowed by.
--
-- Building them takes some 10 seconds for a million requests. Postgres reads a table as it lies on the disk, and needs
-- none of this.
DROP INDEX IF EXISTS idx_request_logs_tenant;
CREATE INDEX idx_request_logs_tenant
    ON request_logs(org_id, app_id, created_at, status, model, provider, media_type, key_id, user_id, cost_usd, latency_ms);
DROP INDEX IF EXISTS idx_request_logs_org_created;
CREATE INDEX idx_request_logs_org_created
    ON request_logs(org_id, created_at, app_id, status, model, provider, media_type, key_id, user_id, cost_usd, latency_ms);
DROP INDEX IF EXISTS idx_request_logs_end_user;
CREATE INDEX idx_request_logs_end_user ON request_logs(org_id, end_user, created_at, status, cost_usd);

-- Nothing is asked by one of these alone since there are organizations, and each was written with every request.
DROP INDEX IF EXISTS idx_request_logs_status;
DROP INDEX IF EXISTS idx_request_logs_model;
DROP INDEX IF EXISTS idx_request_logs_provider;
