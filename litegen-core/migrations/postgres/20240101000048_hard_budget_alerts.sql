-- `entity_limits.hard_budget_alerted_at`: when a budget's hard cap was found
-- spent, in the window that runs now. Its alert goes out once per window, as
-- the soft budget's does (`soft_budget_alerted_at`). A new window, a reset
-- and a higher cap clear it.
--
-- The index serves an org's end users a page at a time, newest first. It is
-- built first: every request reads its limits, and waits from the ALTER to the
-- end of this transaction.
CREATE INDEX IF NOT EXISTS idx_end_users_org_created ON end_users(org_id, created_at);
ALTER TABLE entity_limits ADD COLUMN IF NOT EXISTS hard_budget_alerted_at TIMESTAMPTZ;
