-- That the gateway's operator suspended an organization: since when, and why
-- if they said. Both NULL while it goes on as ever. `status` says `suspended`
-- meanwhile, and was `active` for everybody until now.
--
-- Every signed-in request reads this table, by its key.
ALTER TABLE organizations ADD COLUMN suspended_at TEXT;
ALTER TABLE organizations ADD COLUMN suspended_reason TEXT;
