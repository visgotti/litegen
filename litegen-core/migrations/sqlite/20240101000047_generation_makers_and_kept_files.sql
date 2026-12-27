-- 1. Who made a generation. `user_id` is the person signed in when it was made,
--    or the owner of the API key that made it; NULL for the master key's and
--    for an org's own keys. A person who may read only their own generations
--    reads those they made, and those of the keys they own. Filled here from
--    the request log, whose row has the same id and has named the person
--    since migration 015; a row whose log row is gone stays NULL, and is its
--    key's owner's.
--
-- 2. What a delete couldn't reach. `files_left` is how many of a generation's
--    kept files were in a store litegen no longer has (an app's former
--    bucket, say) when the rest were deleted (`files_deleted_at`). NULL when
--    none were.
--
-- 3. Where a file to delete is: the store that has it (`store`, as the store
--    names itself) and its key there (`object_key`). The URL it was given
--    stops naming it once litegen's address changes. Uploads waiting now are
--    in litegen's own store, under the key their URL ends in. (Not one made
--    from `scope` and `tenant_id`: a deleted org's uploads are filed under the
--    org, and stored under its apps.)
--
-- 4. Indexes for an org's newest generations and requests, its stats, and the
--    keys a person owns.
--
-- 5. What deleting an org or an app left behind until now: its budgets, its
--    keys' and its end users', and the webhook rows written after the delete.
--    A key's row goes only with its org or app.
--
-- Postgres's copy has indexes on `app_id` too, for the foreign keys an app's
-- delete checks; no key here references an app from those tables.

ALTER TABLE generations ADD COLUMN user_id TEXT;
UPDATE generations
SET user_id = (SELECT l.user_id FROM request_logs l WHERE l.id = generations.id)
WHERE user_id IS NULL
  AND EXISTS (SELECT 1 FROM request_logs l WHERE l.id = generations.id AND l.user_id IS NOT NULL);
CREATE INDEX IF NOT EXISTS idx_generations_user ON generations(user_id);
CREATE INDEX IF NOT EXISTS idx_api_keys_owner ON api_keys(owner_user_id);

ALTER TABLE generations ADD COLUMN files_left INTEGER;

ALTER TABLE tenant_file_deletions ADD COLUMN store TEXT;
ALTER TABLE tenant_file_deletions ADD COLUMN object_key TEXT;
UPDATE tenant_file_deletions
SET object_key = substr(url, instr(url, 'litegen/uploads/'))
WHERE size_bytes IS NOT NULL AND instr(url, 'litegen/uploads/') > 0;

CREATE INDEX IF NOT EXISTS idx_generations_org_created ON generations(org_id, created_at);
CREATE INDEX IF NOT EXISTS idx_request_logs_org_created ON request_logs(org_id, created_at);

DELETE FROM entity_limits
WHERE (org_id IS NOT NULL AND NOT EXISTS (SELECT 1 FROM organizations o WHERE o.id = entity_limits.org_id))
   OR (entity_type = 'app' AND NOT EXISTS (SELECT 1 FROM applications a WHERE a.id = entity_limits.entity_id))
   OR (entity_type = 'key' AND NOT EXISTS (SELECT 1 FROM api_keys k WHERE k.id = entity_limits.entity_id));
DELETE FROM webhook_outbox WHERE NOT EXISTS (SELECT 1 FROM api_keys k WHERE k.id = webhook_outbox.key_id);
DELETE FROM webhook_deliveries WHERE NOT EXISTS (SELECT 1 FROM api_keys k WHERE k.id = webhook_deliveries.key_id);
