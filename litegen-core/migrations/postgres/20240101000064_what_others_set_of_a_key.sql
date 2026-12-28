-- api_keys.set_by_others: what somebody other than the person a key belongs to set of it, as JSON: its quota, its rate, its
-- expiry, its scopes and its limits, each where one is set. Whoever may write no keys but their own may make that tighter, and go
-- back up to it, and no further (`management::set_by_others`). NULL: nobody set anything.
--
-- 065 fills it in for the keys there are.
--
-- Every request reads its key and waits for the ALTER, which only changes the catalog and takes no time.
ALTER TABLE api_keys ADD COLUMN IF NOT EXISTS set_by_others TEXT;
