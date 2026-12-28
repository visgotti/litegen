-- The addresses of keys' webhooks out of the audit log.
--
-- Such an address can hold a secret, in its path or its query (Slack's and Discord's do). `GET /v1/keys` shows it to whoever may read
-- the key, but the entry about a change of the key kept all of it, before and after, for good, and is read by some who may not: the
-- operator of a hosted gateway, an `admin` key of another application. An entry has the host of it now, and this leaves the same in
-- those there are. What isn't an address with a scheme becomes `[redacted]`. An entry that has the host alone stays as it is, so
-- this can be run again, after a rolling upgrade say, in which an older server still wrote some (docs/upgrading.md).
WITH urls AS (
    SELECT id, json_extract(before_json, '$.webhook_url') AS url FROM audit_log
    WHERE action = 'key.update' AND CASE WHEN json_valid(before_json) THEN json_type(before_json, '$.webhook_url') = 'text' END
), behind_the_scheme AS (
    SELECT id, CASE WHEN instr(url, '://') > 0 THEN substr(url, instr(url, '://') + 3) END AS rest FROM urls WHERE url GLOB '*[/?#@\]*'
), authorities AS (
    SELECT id, substr(rest, 1, min(instr(rest || '/', '/'), instr(rest || '?', '?'), instr(rest || '#', '#'), instr(rest || '\', '\')) - 1) AS authority FROM behind_the_scheme
), without_a_user AS (
    -- Behind the last @: what is left of it once its end, up to one, is cut off.
    SELECT id, replace(authority, rtrim(authority, replace(authority, '@', '')), '') AS host FROM authorities
), hosts AS (
    SELECT id, CASE WHEN substr(host, 1, 1) = '[' THEN substr(host, 1, instr(host, ']')) ELSE substr(host, 1, instr(host || ':', ':') - 1) END AS host FROM without_a_user
)
UPDATE audit_log SET before_json = json_set(before_json, '$.webhook_url', COALESCE(NULLIF(hosts.host, ''), '[redacted]')) FROM hosts WHERE hosts.id = audit_log.id;

WITH urls AS (
    SELECT id, json_extract(after_json, '$.webhook_url') AS url FROM audit_log
    WHERE action = 'key.update' AND CASE WHEN json_valid(after_json) THEN json_type(after_json, '$.webhook_url') = 'text' END
), behind_the_scheme AS (
    SELECT id, CASE WHEN instr(url, '://') > 0 THEN substr(url, instr(url, '://') + 3) END AS rest FROM urls WHERE url GLOB '*[/?#@\]*'
), authorities AS (
    SELECT id, substr(rest, 1, min(instr(rest || '/', '/'), instr(rest || '?', '?'), instr(rest || '#', '#'), instr(rest || '\', '\')) - 1) AS authority FROM behind_the_scheme
), without_a_user AS (
    -- Behind the last @: what is left of it once its end, up to one, is cut off.
    SELECT id, replace(authority, rtrim(authority, replace(authority, '@', '')), '') AS host FROM authorities
), hosts AS (
    SELECT id, CASE WHEN substr(host, 1, 1) = '[' THEN substr(host, 1, instr(host, ']')) ELSE substr(host, 1, instr(host || ':', ':') - 1) END AS host FROM without_a_user
)
UPDATE audit_log SET after_json = json_set(after_json, '$.webhook_url', COALESCE(NULLIF(hosts.host, ''), '[redacted]')) FROM hosts WHERE hosts.id = audit_log.id;
