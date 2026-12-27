-- 1. Who made the generations there are (047), from the request log, whose row
--    has the same id and has named the person since migration 015. A row whose
--    log row is gone stays NULL, and is its key's owner's. Those still running
--    are left to 057: litegen writes to their rows all the time, and would
--    wait for this statement.
--
-- 2. What deleting an org or an app left behind until now: its budgets, its
--    keys' and its end users', and the webhook rows written after the delete.
--    A key's row goes only with its org or app.
--
-- 3. Which of the keys already inactive were revoked (046). One whose last
--    block, unblock or revoke in the audit log is a block stays blocked. Every
--    other one counts as revoked: a blocked key taken for revoked costs its
--    user a new key, while a revoked one taken for blocked could be switched
--    on again.
--
-- All read whole tables, some ten seconds for a million generations.
-- Everything is read and written meanwhile, but for the rows this changes.
UPDATE generations g
SET user_id = l.user_id
FROM request_logs l
WHERE l.id = g.id AND l.user_id IS NOT NULL AND g.user_id IS NULL AND g.status NOT IN ('pending', 'processing');

DELETE FROM entity_limits l
WHERE (l.org_id IS NOT NULL AND NOT EXISTS (SELECT 1 FROM organizations o WHERE o.id = l.org_id))
   OR (l.entity_type = 'app' AND NOT EXISTS (SELECT 1 FROM applications a WHERE a.id = l.entity_id))
   OR (l.entity_type = 'key' AND NOT EXISTS (SELECT 1 FROM api_keys k WHERE k.id = l.entity_id));
DELETE FROM webhook_outbox w WHERE NOT EXISTS (SELECT 1 FROM api_keys k WHERE k.id = w.key_id);
DELETE FROM webhook_deliveries w WHERE NOT EXISTS (SELECT 1 FROM api_keys k WHERE k.id = w.key_id);

UPDATE api_keys SET revoked_at = CURRENT_TIMESTAMP
WHERE NOT is_active AND id NOT IN (
    SELECT newest.target_id FROM (
        SELECT target_id, action, ROW_NUMBER() OVER (PARTITION BY target_id ORDER BY created_at DESC, id DESC) AS place
        FROM audit_log
        WHERE target_type = 'api_key' AND action IN ('key.block', 'key.unblock', 'key.revoke')
    ) AS newest
    WHERE newest.place = 1 AND newest.action = 'key.block'
);
