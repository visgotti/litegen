-- `entity_limits.hard_budget_alerted_at`: when a budget's hard cap was found
-- spent, in the window that runs now. Its alert goes out once per window, as
-- the soft budget's does (`soft_budget_alerted_at`). A new window, a reset
-- and a higher cap clear it.
--
-- The index serves an org's end users a page at a time, newest first.
ALTER TABLE entity_limits ADD COLUMN hard_budget_alerted_at DATETIME;
CREATE INDEX IF NOT EXISTS idx_end_users_org_created ON end_users(org_id, created_at);
