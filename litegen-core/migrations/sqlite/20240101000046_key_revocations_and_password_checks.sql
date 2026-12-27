-- 046: a revoked API key stays revoked, password checks are counted by
-- address, and an org's model pool can allow no model.
--
-- api_keys.revoked_at: when DELETE /v1/keys/{id} revoked the key. Nothing
-- clears it, and a key that has it never works again. A revoke used to write
-- only what a block writes (is_active), so unblocking the key undid it.
-- api_keys.blocked_by: who blocked the key: an account's id, `master-key`, or
-- the id of a key that belongs to its org. The key's owner may lift only a
-- block of their own. NULL on a blocked key means it was blocked before this
-- migration, by someone not recorded.
ALTER TABLE api_keys ADD COLUMN revoked_at TIMESTAMP NULL;
ALTER TABLE api_keys ADD COLUMN blocked_by TEXT NULL;
-- Of the keys already inactive, one whose last block, unblock or revoke in the
-- audit log is a block stays blocked. Every other one counts as revoked: a
-- blocked key taken for revoked costs its user a new key, while a revoked one
-- taken for blocked could be switched on again.
UPDATE api_keys SET revoked_at = CURRENT_TIMESTAMP
WHERE NOT is_active AND id NOT IN (
    SELECT newest.target_id FROM (
        SELECT target_id, action, ROW_NUMBER() OVER (PARTITION BY target_id ORDER BY created_at DESC, id DESC) AS place
        FROM audit_log
        WHERE target_type = 'api_key' AND action IN ('key.block', 'key.unblock', 'key.revoke')
    ) AS newest
    WHERE newest.place = 1 AND newest.action = 'key.block'
);

-- login_attempts: one row for each password about to be checked, at a login,
-- at an invitation accepted by an existing account and at a change of one's
-- own password. `success` turns true when the password was right; until then
-- the row counts as a failure, so checks made side by side count too.
-- `address` is where the request came from (an IPv6 address by its /64):
-- failures count by email and address, and by email alone with a higher limit.
-- The rows from before have no id and no address, and nearly all are too old
-- to count, so they go. From now on each check deletes those too old to count.
DELETE FROM login_attempts;
ALTER TABLE login_attempts ADD COLUMN id TEXT NULL;
ALTER TABLE login_attempts ADD COLUMN address TEXT NULL;
CREATE UNIQUE INDEX IF NOT EXISTS idx_login_attempts_id ON login_attempts(id);
CREATE INDEX IF NOT EXISTS idx_login_attempts_attempted_at ON login_attempts(attempted_at);

-- organizations.allows_no_model: an empty model pool (org_allowed_models)
-- then allows no model, where it otherwise allows every model. It is
-- `mode: select` with an empty list at PUT /v1/orgs/{id}/allowed-models.
ALTER TABLE organizations ADD COLUMN allows_no_model BOOLEAN NOT NULL DEFAULT FALSE;
