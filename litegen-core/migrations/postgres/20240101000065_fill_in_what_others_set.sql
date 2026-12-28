-- What somebody else had set of a key before 064, as far as the audit log tells: of its limits, whoever saved them last; of its
-- quota and its rate, whoever changed them last. Where that was somebody else than the person the key belongs to, it holds that
-- person as it stands. Where the log doesn't tell, they go on as free as they were. A key that belongs to nobody holds nobody.
--
-- Each entry says who did it: by their account, by a key of theirs, or, in older ones, by the address they had. An entry about a
-- quota is one that changed it: it says itself what was there before, or the entry before it does.
--
-- jsonb refuses text that isn't JSON, or has a `\u0000` in it. litegen writes neither, but should somebody else have, the upgrade goes
-- on without this, with a warning.
--
-- It reads the audit log once, a second or two for a million entries, and writes only the keys it finds.
DO $$ BEGIN
WITH entries AS (
    SELECT a.id, a.target_type, a.target_id AS key_id, a.action, a.created_at,
        CASE
            WHEN a.actor_user_id IS NOT NULL THEN a.actor_user_id = k.owner_user_id
            WHEN a.actor_key_id IS NOT NULL THEN COALESCE(by_key.owner_user_id = k.owner_user_id, FALSE)
            ELSE COALESCE(LOWER(a.actor_label) = LOWER(u.email), FALSE)
        END AS own,
        CASE WHEN left(a.before_json, 1) = '{' AND strpos(a.before_json, '\u0000') = 0 THEN a.before_json::jsonb END AS before_it,
        CASE WHEN left(a.after_json, 1) = '{' AND strpos(a.after_json, '\u0000') = 0 THEN a.after_json::jsonb END AS left_it
    FROM audit_log a
    JOIN api_keys k ON k.id = a.target_id
    LEFT JOIN users u ON u.id = k.owner_user_id
    LEFT JOIN api_keys by_key ON by_key.id = a.actor_key_id
    WHERE k.owner_user_id IS NOT NULL
      AND ((a.target_type = 'api_key' AND a.action IN ('key.create', 'key.update')) OR (a.target_type = 'key_limits' AND a.action = 'limits.update'))
), said AS (
    SELECT id, key_id, action, created_at, own, before_it IS NOT NULL AS says_before, LAG(id) OVER earlier IS NOT NULL AS has_earlier,
        left_it ->> 'token_quota' AS quota, before_it ->> 'token_quota' AS quota_before, LAG(left_it ->> 'token_quota') OVER earlier AS quota_earlier,
        left_it ->> 'rpm_limit' AS rate, before_it ->> 'rpm_limit' AS rate_before, LAG(left_it ->> 'rpm_limit') OVER earlier AS rate_earlier
    FROM entries
    WHERE target_type = 'api_key' AND left_it IS NOT NULL
    WINDOW earlier AS (PARTITION BY key_id ORDER BY created_at, id)
), quotas AS (
    SELECT key_id, own, ROW_NUMBER() OVER (PARTITION BY key_id ORDER BY created_at DESC, id DESC) AS place
    FROM said
    WHERE action = 'key.update' AND ((says_before AND quota IS DISTINCT FROM quota_before) OR (NOT says_before AND has_earlier AND quota IS DISTINCT FROM quota_earlier))
), rates AS (
    SELECT key_id, own, ROW_NUMBER() OVER (PARTITION BY key_id ORDER BY created_at DESC, id DESC) AS place
    FROM said
    WHERE action = 'key.update' AND ((says_before AND rate IS DISTINCT FROM rate_before) OR (NOT says_before AND has_earlier AND rate IS DISTINCT FROM rate_earlier))
), saves AS (
    SELECT key_id, own, ROW_NUMBER() OVER (PARTITION BY key_id ORDER BY created_at DESC, id DESC) AS place
    FROM entries
    WHERE target_type = 'key_limits'
), held AS (
    SELECT k.id AS key_id, CASE WHEN q.key_id IS NOT NULL THEN k.token_quota END AS quota, CASE WHEN r.key_id IS NOT NULL AND k.rpm_limit > 0 THEN k.rpm_limit END AS rate,
        CASE WHEN l.entity_id IS NOT NULL THEN jsonb_build_object('max_budget_usd', l.max_budget_usd, 'soft_budget_usd', l.soft_budget_usd, 'budget_duration', l.budget_duration, 'max_parallel_requests', l.max_parallel_requests, 'rpm_limit', l.rpm_limit, 'allowed_models', l.allowed_models::jsonb) END AS limits
    FROM api_keys k
    LEFT JOIN quotas q ON q.key_id = k.id AND q.place = 1 AND NOT q.own
    LEFT JOIN rates r ON r.key_id = k.id AND r.place = 1 AND NOT r.own
    LEFT JOIN saves s ON s.key_id = k.id AND s.place = 1 AND NOT s.own
    LEFT JOIN entity_limits l ON l.entity_type = 'key' AND l.entity_id = s.key_id
        AND (l.max_budget_usd IS NOT NULL OR l.soft_budget_usd IS NOT NULL OR l.allowed_models IS NOT NULL OR l.max_parallel_requests IS NOT NULL OR l.rpm_limit IS NOT NULL)
)
UPDATE api_keys SET set_by_others = jsonb_strip_nulls(jsonb_build_object('token_quota', held.quota, 'rpm_limit', held.rate, 'limits', held.limits))::text
FROM held
WHERE held.key_id = api_keys.id AND (held.quota IS NOT NULL OR held.rate IS NOT NULL OR held.limits IS NOT NULL);
EXCEPTION WHEN invalid_text_representation OR untranslatable_character THEN
    RAISE WARNING 'an entry of the audit log is no JSON that jsonb can read, so nobody is held to what others set of their keys before this upgrade';
END $$;
