-- An index for the keys a person owns, and one for the check of a deleted app
-- (052).
CREATE INDEX IF NOT EXISTS idx_api_keys_owner ON api_keys(owner_user_id);
CREATE INDEX IF NOT EXISTS idx_api_keys_app ON api_keys(app_id);
