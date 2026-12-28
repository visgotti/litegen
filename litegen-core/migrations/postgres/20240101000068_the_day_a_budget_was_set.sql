-- entity_limits.budget_day: the day of the month that a budget of months (`1mo`) was set on. Each of its windows ends on that day, or
-- on the last one of a month without it. Before, the next end was counted from the last one, so a budget of the 31st ended on the 28th
-- from its first February on. NULL: nothing is known but `budget_reset_at`, whose day counts.
--
-- 069 fills it in for the budgets there are.
--
-- Every request reads its budgets and waits for the ALTER, which only changes the catalog and takes no time.
ALTER TABLE entity_limits ADD COLUMN IF NOT EXISTS budget_day INTEGER;
