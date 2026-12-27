-- 046: a revoked API key stays revoked, password checks are counted by
-- address, and an org's model pool can allow no model.
--
-- login_attempts: one row for each password about to be checked, at a login,
-- at an invitation accepted by an existing account and at a change of one's
-- own password. `success` turns true when the password was right; until then
-- the row counts as a failure, so checks made side by side count too.
-- `address` is where the request came from (an IPv6 address by its /64):
-- failures count by email and address, and by email alone with a higher limit.
-- The rows from before have no id and no address, and nearly all are too old
-- to count, so they go. From now on each check deletes those too old to count.
DELETE FROM login_attempts;
ALTER TABLE login_attempts ADD COLUMN IF NOT EXISTS id TEXT NULL;
ALTER TABLE login_attempts ADD COLUMN IF NOT EXISTS address TEXT NULL;
CREATE UNIQUE INDEX IF NOT EXISTS idx_login_attempts_id ON login_attempts(id);
CREATE INDEX IF NOT EXISTS idx_login_attempts_attempted_at ON login_attempts(attempted_at);

-- organizations.allows_no_model: an empty model pool (org_allowed_models)
-- then allows no model, where it otherwise allows every model. It is
-- `mode: select` with an empty list at PUT /v1/orgs/{id}/allowed-models.
ALTER TABLE organizations ADD COLUMN IF NOT EXISTS allows_no_model BOOLEAN NOT NULL DEFAULT FALSE;

-- api_keys.revoked_at: when DELETE /v1/keys/{id} revoked the key. Nothing
-- clears it, and a key that has it never works again. A revoke used to write
-- only what a block writes (is_active), so unblocking the key undid it.
-- api_keys.blocked_by: who blocked the key: an account's id, `master-key`, or
-- the id of a key that belongs to its org. The key's owner may lift only a
-- block of their own. NULL on a blocked key means it was blocked before this
-- migration, by someone not recorded.
-- 049 tells which of the keys already inactive were revoked. These two come
-- last: every request reads its key, and waits from here to the end of this
-- transaction.
ALTER TABLE api_keys ADD COLUMN IF NOT EXISTS revoked_at TIMESTAMPTZ NULL;
ALTER TABLE api_keys ADD COLUMN IF NOT EXISTS blocked_by TEXT NULL;
