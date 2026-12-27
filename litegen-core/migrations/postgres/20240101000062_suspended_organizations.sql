-- That the gateway's operator suspended an organization: since when, and why
-- if they said. Both NULL while it goes on as ever. `status` says `suspended`
-- meanwhile, and was `active` for everybody until now.
--
-- Every signed-in request reads this table and waits for the ALTER, which only
-- changes the catalog and takes no time.
ALTER TABLE organizations
    ADD COLUMN IF NOT EXISTS suspended_at TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS suspended_reason TEXT;
