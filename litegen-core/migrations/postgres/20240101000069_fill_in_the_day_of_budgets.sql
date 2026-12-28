-- The day that the budgets of months from before 068 were set on, where it is one that not every month has. A budget whose window ends at
-- the very time of day that its row was made has gone on from there: one that was begun anew since ends at another. Of the others
-- nothing is known, and they go on from the day they end on now.
UPDATE entity_limits SET budget_day = CAST(EXTRACT(DAY FROM created_at AT TIME ZONE 'UTC') AS INTEGER)
WHERE budget_duration LIKE '%mo'
  AND CAST(created_at AT TIME ZONE 'UTC' AS TIME) = CAST(budget_reset_at AT TIME ZONE 'UTC' AS TIME)
  AND EXTRACT(DAY FROM created_at AT TIME ZONE 'UTC') > 28;
