-- Indexes for an org's newest generations, and for what a person made.
--
-- Built plainly, in this transaction, for the reason 039's header gives.
-- Writes to `generations` wait until both are built, a few seconds for a
-- million rows; reads go on. On tens of millions of rows, build them
-- beforehand with litegen running (docs/RUNBOOK.md, "Migration failures on
-- upgrade"; `user_id` has to be added first): this migration then finds them
-- and moves on.
--
-- Each table's indexes are a step of their own (052, 053, 055, 056), which
-- writes no rows. An old replica goes on writing meanwhile, with one row or
-- table in hand when it wants the next: a step that had two could wait for it
-- while it waits for the step. No table waits for another's build either.
CREATE INDEX IF NOT EXISTS idx_generations_org_created ON generations(org_id, created_at);
CREATE INDEX IF NOT EXISTS idx_generations_user ON generations(user_id);
