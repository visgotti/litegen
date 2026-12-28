-- The addresses of keys' webhooks out of the audit log.
--
-- Such an address can hold a secret, in its path or its query (Slack's and Discord's do). `GET /v1/keys` shows it to whoever may read
-- the key, but the entry about a change of the key kept all of it, before and after, for good, and is read by some who may not: the
-- operator of a hosted gateway, an `admin` key of another application. An entry has the host of it now, and this leaves the same in
-- those there are. What isn't an address with a scheme becomes `[redacted]`. An entry that has the host alone stays as it is, so
-- this can be run again, after a rolling upgrade say, in which an older server still wrote some (docs/upgrading.md).
--
-- An entry is text, and only the address in it is written anew. A name that somebody gave a key can't be taken for one: a quote in it
-- has a backslash before it.
UPDATE audit_log SET
    before_json = regexp_replace(
        regexp_replace(before_json, '"webhook_url":\s*"[A-Za-z][A-Za-z0-9+.-]*://(?:[^"/?#\\]*@)?(\[[^]"]*\]|[^]["/?#@:\\]+)(?:[^"\\]|\\.)*"', '"webhook_url":"\1"'),
        '"webhook_url":\s*"[^"/?#@\\]*(?:[/?#@]|\\.)(?:[^"\\]|\\.)*"', '"webhook_url":"[redacted]"'),
    after_json = regexp_replace(
        regexp_replace(after_json, '"webhook_url":\s*"[A-Za-z][A-Za-z0-9+.-]*://(?:[^"/?#\\]*@)?(\[[^]"]*\]|[^]["/?#@:\\]+)(?:[^"\\]|\\.)*"', '"webhook_url":"\1"'),
        '"webhook_url":\s*"[^"/?#@\\]*(?:[/?#@]|\\.)(?:[^"\\]|\\.)*"', '"webhook_url":"[redacted]"')
WHERE action = 'key.update' AND (before_json ~ '"webhook_url":\s*"[^"/?#@\\]*(?:[/?#@]|\\.)(?:[^"\\]|\\.)*"' OR after_json ~ '"webhook_url":\s*"[^"/?#@\\]*(?:[/?#@]|\\.)(?:[^"\\]|\\.)*"');
