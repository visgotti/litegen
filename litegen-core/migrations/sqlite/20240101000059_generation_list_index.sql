-- What narrows a list of generations (`GET /v1/generations?status=failed`) is in
-- the index that finds an application's. The page itself was quick. How many
-- there are was counted by reading every row of the application's, prompt and
-- files and all: half a second for 200,000 of them, 20 ms now.
--
-- Postgres counts them in 0.1 s without it, and would have to keep two such
-- indexes for a while: dropping the old one in the step that builds the new one
-- would hold up whoever reads.
DROP INDEX IF EXISTS idx_generations_tenant;
CREATE INDEX idx_generations_tenant ON generations(org_id, app_id, created_at, status, media_type, model, key_id, user_id);
