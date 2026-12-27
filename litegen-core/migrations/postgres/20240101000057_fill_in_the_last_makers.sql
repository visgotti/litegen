-- Who made the generations that 049 left out (047), since they were running
-- then, whether or not they have ended since. A step of its own, and the
-- last, since litegen writes to these rows all the time (051's header).
UPDATE generations g
SET user_id = l.user_id
FROM request_logs l
WHERE l.id = g.id AND l.user_id IS NOT NULL AND g.user_id IS NULL;
