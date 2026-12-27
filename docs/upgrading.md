# Changing to a new version, and back

## The steps

1. **Save the database** ([backups](deploying.md#backups)). It is the only way back: the new version changes the
   database when it starts, and an older one doesn't start on it any more.
2. **Read what the version asks of you:** "Do this when you upgrade" in the [changelog](../CHANGELOG.md), and
   [the table below](#coming-from-an-earlier-version) if yours is some versions old.
3. **Bring it in:**

   | You run it with | Do this |
   |---|---|
   | [Compose](deploying.md#compose) | `git pull && docker compose up -d --build` |
   | [One container](deploying.md#one-container) | `git pull && docker build -t litegen .`, then `docker stop litegen && docker rm litegen` and the same `docker run …` as before, on the same volume |
   | [`deploy.js`](deploying.md#a-droplet-by-script) | `git pull && npm ci && node deploy.js proxy`, then `node deploy.js web` for the dashboard. It saves the database itself. |
   | [From source](development.md#run-it-from-source) | `git pull`, stop it, build, start |

   With Compose, `--build` matters: without it `docker compose up -d` says "Running" and goes on with the version it
   has built before.
4. **See that it runs.** The log names the version, with its commit, in its first lines: `docker compose logs litegen`.

**How long it takes.** The database is changed in seconds, unless it is very large ([SQLite](#a-large-request-log-on-sqlite),
[Postgres](#large-tables-on-postgres)). A server that is told to stop finishes the requests it has first, for up to two and a half minutes. Then nobody is
served until the new one is up, a few seconds. With [several servers](#several-servers-one-after-the-other)
somebody always is.

## Back to the version before

What was written since the backup is lost. With Compose, in its folder:

```bash
docker compose stop litegen
docker compose exec -T db dropdb -U litegen --force litegen
docker compose exec -T db createdb -U litegen litegen
docker compose exec -T db pg_restore -U litegen -d litegen --no-owner --exit-on-error < backups/litegen.dump
git checkout <the commit you ran before>
docker compose up -d --build
```

With one container, put the backup in its place ([how](deploying.md#with-one-container)) and run the older image. With
`deploy.js`, [the runbook](RUNBOOK.md#rolling-a-deploy-back) goes through it.

Kept files aren't in the database's backup, and going back leaves them as they are.

## When the new version doesn't start

The last lines of its log say why, and what to do. Two that come with an upgrade:

- **A migration this version doesn't contain** (`a newer litegen has used this database`): a newer LiteGen has used
  this database. Run that version, or go back as above.
- **A setting it no longer takes.** Since December 2026 LiteGen refuses to start on a setting that can't be right, where it
  used to ignore it. The message names the setting, or the line of `.env`.

More: [migration failures](RUNBOOK.md#migration-failures-on-upgrade).

## Several servers, one after the other

Each new one changes the database when it starts, and the old ones go on running beside it. Finish the round quickly:

- **An old server that stops can't start again** once a new one has been there.
- While both versions run, some things work on one and not on the other: a link just handed out, a sign-in just made.
  They work when the last old one has stopped.
- **Large tables:** [build their indexes before](#large-tables-on-postgres).
- **After the last old one has stopped**, some versions want a few statements run: see the table.

## Coming from an earlier version

Find the version you run now by its date (`git log -1 --format=%ad --date=short`, before the pull), and do what stands
beside every later one.

| Your version is from before | What to look at |
|---|---|
| the one that is next (nothing published yet: see the [changelog](../CHANGELOG.md#unreleased)) | [Keys that were revoked](#keys-that-were-revoked). A retention you set, if files lie on litegen's own disk: [it holds there now](#files-on-litegens-own-disk). With an S3 bucket: [leftovers in it](#leftovers-in-an-s3-bucket), once. A large request log: [a standstill on SQLite](#a-large-request-log-on-sqlite), and [pictures in the database](RUNBOOK.md#pictures-in-the-database) to be rid of. With several servers: [new models first off](#jobs-in-flight-across-an-upgrade), and [statements to run after](#after-the-last-old-server-has-stopped). A backup that copies the SQLite file: [it is three files now](RUNBOOK.md#a-sqlite-databases-files). A large Postgres: [indexes before](#large-tables-on-postgres). |
| 2026-11-16 | Everybody [signs in again](#sessions-across-the-044-upgrade), once. [Reset links](#reset-and-invitation-links-across-the-041-upgrade) handed out before stop working. [Header tokens](#provider-header-tokens-in-old-audit-entries) that the audit log had kept: change them in hosted mode. In hosted mode, [the operator's entries](#operator-entries-in-the-default-orgs-audit-log) move out of the default organization's log. A large Postgres: [indexes before](#large-tables-on-postgres). |
| 2026-11-13 | API keys act for the person who made them: [find the ones that stop](#keys-whose-owner-has-left). |

## Keys whose owner has left

Since 2026-11-06 an API key acts for the person who made it, and since 2026-11-11 for whoever rotated it last. It stops
when they leave the organization ([the rule](RUNBOOK.md#a-key-stopped-working-after-someone-left)).

- **Keys made by keys before then** had no owner. The upgrade (migration 025) gives each the owner of the key that made it,
  read from the audit log. One the log doesn't name stays the organization's: it outlives the person behind it until
  somebody revokes or rotates it.
- **Rotations from before 2026-11-11 can't be traced.** If somebody who could rotate keys (an Owner or Admin) has left,
  rotate the organization's `admin`-scope keys and change the services that use them. On a single-tenant server rotate them with
  the master key, so that they stay the deployment's.

List the keys that stopped because their owner left (SQLite; on Postgres write `k.is_active` and `NOT u.is_active`):

```sql
SELECT k.id, k.name, k.owner_user_id FROM api_keys k
LEFT JOIN users u ON u.id = k.owner_user_id
LEFT JOIN organization_members m ON m.user_id = k.owner_user_id
  AND m.org_id = COALESCE(k.org_id, '00000000-0000-0000-0000-000000000001')
WHERE k.is_active = 1 AND k.owner_user_id IS NOT NULL
  AND (u.id IS NULL OR u.is_active = 0 OR m.user_id IS NULL);
```

## Keys that were revoked

Before migration 046 a revoke and a block left the same mark on a key. The upgrade reads the audit log for each inactive one:
a key whose last entry there is a block stays blocked, and every other counts as revoked, for good. (The other way round, a
revoked key could be switched on again.) List what it made of them, and make new keys for the ones that were only meant to
be paused:

```sql
SELECT id, name, revoked_at FROM api_keys WHERE NOT is_active ORDER BY name;
```

## Files on litegen's own disk

LiteGen's own disk used to delete each file after 7 days, whatever retention was set. Now one that somebody set holds
there too, in `litegen.yaml`, in the gateway's settings or on an application. So where you had set more than 7 days, or 0 for
good, files stay longer than they did: see that the disk has the room, or set fewer days
([how long files are kept](storage-access.md#retention-and-deleting)). With nothing set the 7 days stay, and a start says so.

What was deleted before doesn't come back.

## Leftovers in an S3 bucket

Two kinds, from before migration 047, to delete once. Later versions leave none.

**Pictures sent as references.** Delete the objects under `litegen/refs/` that are over an hour old. Earlier versions published
them for vendors that take only links, and never deleted them from a bucket. (On a local disk they were.)

**Second copies of pictures.** With `image_storage.backend: s3`, or an application's own bucket, a picture asked for with
`response_format: b64_json` was stored twice, and its generation names only the second copy. The first is an object right
under the image prefix (`litegen/images/<uuid>.png`, or the `path_prefix`), where nothing is put any more: a picture now lies
in its generation's folder. Pictures that callers still use lie there too, some of them named nowhere: until 2026-10-30 LiteGen
kept no row for a picture. So only an object that passes all three may go:

- it was put there after LiteGen began to keep a row for each picture (the first query);
- it was put there before the upgrade;
- its URL is not on the list of the second query.

```sql
-- Leave everything older than this.
SELECT MIN(created_at) FROM generations WHERE media_type = 'image';
-- Leave everything named here. Postgres:
SELECT a->>'url' FROM generations g CROSS JOIN LATERAL jsonb_array_elements(g.metadata::jsonb->'assets') a
WHERE g.media_type = 'image' AND g.files_deleted_at IS NULL
UNION SELECT output_value FROM request_artifacts WHERE media_type = 'image' AND output_kind = 'url';
-- SQLite:
SELECT json_extract(a.value, '$.url') FROM generations g, json_each(g.metadata, '$.assets') a
WHERE g.media_type = 'image' AND g.files_deleted_at IS NULL
UNION SELECT output_value FROM request_artifacts WHERE media_type = 'image' AND output_kind = 'url';
```

Move them to another folder of the bucket first, and delete them once nobody has missed one: a deleted object doesn't
come back.

## A large request log on SQLite

The next version builds three indexes of the request log anew (migration 060), some 10 seconds for a million logged
requests. Nobody is served meanwhile. If yours is that large, [bound it](RUNBOOK.md#database-growing-what-grows-and-how-to-bound-it) first.

## Large tables on Postgres

An upgrade builds indexes, a table at a time, and whoever writes to that table waits meanwhile: about a second for a million
rows. Reads go on. A request waits half a minute at most and then fails, so on tens of millions of rows build them yourself beforehand, while the old version runs, and the
upgrade finds them there. Run each statement on its own, as `psql` does when you type them one at a time:
`CONCURRENTLY` refuses to run in a transaction, and two statements sent together count as one.

**From before 2026-11-16** (migration 039, on `request_artifacts`):

```sql
CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_request_artifacts_served_generation
    ON request_artifacts (output_value) WHERE output_kind = 'generation';
```

**For the next version** (migrations 049 to 063). The first line adds a column that 047 adds, which takes no time and which the
old version doesn't notice:

```sql
ALTER TABLE generations ADD COLUMN IF NOT EXISTS user_id TEXT;
CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_generations_user ON generations(user_id);
CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_generations_org_created ON generations(org_id, created_at);
CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_request_logs_org_created ON request_logs(org_id, created_at);
CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_request_logs_app ON request_logs(app_id);
CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_request_artifacts_app ON request_artifacts(app_id);
CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_webhook_deliveries_app ON webhook_deliveries(app_id);
CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_generations_files_kept ON generations(id) WHERE files_deleted_at IS NULL;
```

Check each before you go on, by its name:

```sql
SELECT indisvalid FROM pg_index WHERE indexrelid = 'idx_generations_user'::regclass;
```

An `f` means the build was cancelled or failed. Take the index away (`DROP INDEX CONCURRENTLY idx_generations_user;`) and build
it again. Never leave one like that: the upgrade would keep it, and what it is there for would read the whole table.

Two things more about the next version. It looks up who made each generation (049), about ten seconds for a million, with everything
read and written meanwhile. And it writes each row it fills in anew, so `generations` can take up to twice its room on
disk until Postgres has cleaned up.

## Jobs in flight across an upgrade

With several servers, any of them takes any running job. From the next version on, a server that doesn't know a job's
model, or has no key for its vendor, leaves the job to the others. **The versions until 2026-12-23 (`b18f578`) fail such a job at
once**, `Model not supported: …`, though its vendor goes on to make it. So when you upgrade from one of those:

1. **Turn the new models off** until every server runs the new version (dashboard, Gateway → Models, or `PATCH /v1/admin/models/{id}`
   with `{"disabled": true}`): TokenHub's and MiniMax's, which the older ones can't ask about.
2. **Let the jobs of models that are gone finish first.** `tokenhub/yt-video-2.0` is gone since `b18f578`:
   `SELECT count(*) FROM generations WHERE model = 'tokenhub/yt-video-2.0' AND status IN ('pending', 'processing')` should say 0
   before you upgrade.

A single server that is stopped and started again has no older one beside it: only the second applies.

## After the last old server has stopped

From a version before migration 046, one after the other. What an old server wrote after the first new one had been there lacks
what the upgrade filled in: a key revoked there looks blocked, so it could be switched on again, and a person who may see only
their own generations doesn't find one made there. On Postgres:

```sql
UPDATE api_keys SET revoked_at = now()
WHERE NOT is_active AND revoked_at IS NULL AND blocked_by IS NULL AND id NOT IN (
    SELECT target_id FROM (
        SELECT target_id, action, ROW_NUMBER() OVER (PARTITION BY target_id ORDER BY created_at DESC, id DESC) AS place
        FROM audit_log WHERE target_type = 'api_key' AND action IN ('key.block', 'key.unblock', 'key.revoke')
    ) AS newest WHERE place = 1 AND action = 'key.block');
UPDATE generations g SET user_id = l.user_id
FROM request_logs l WHERE l.id = g.id AND l.user_id IS NOT NULL AND g.user_id IS NULL;
```

An old server also goes on keeping prompts where 054 cleared them: a cancelled job's in the audit log, and a deleted one's in what
its webhook sent. Run the three statements of 054 once more too
([the file](../litegen-core/migrations/postgres/20240101000054_prompts_out_of_the_logs.sql)).

## Reset and invitation links across the 041 upgrade

Migration 041 (2026-11-15) keeps only a hash of each reset and invitation token, so a copy of the database holds none that
works.

1. Reset links handed out before the upgrade stop working (`invalid_token`). They lived an hour anyway: issue them again.
2. Invitations made before it work until they run out, 7 days after they were made. Nothing to do.
3. While old and new servers run side by side, a link that a new one hands out fails on an old one (`invitation_not_found`,
   `invalid_token`), and neither can confirm a reset link of the other's. A new one accepts invitations that old ones made. A
   failed try uses nothing up: the same link works once it reaches a new server.
   Finish the round before you hand out links, for a second reason too. An old server looks a token up as it is stored, so the
   stored hash itself works as the token there. Anybody with a copy of the database could accept a new invitation, or take an
   account over by an unused reset link.
4. **Going back** means restoring the backup, which holds no hashed tokens, so nothing more is needed.
   Only if you keep the new database and delete the newer rows from `_sqlx_migrations` to start an older version (unsupported: the next
   upgrade can't run those migrations again cleanly), first delete what the old version would take a stored hash for. Accepted
   invitations can stay:
   ```sql
   DELETE FROM password_resets WHERE used_at IS NULL;
   DELETE FROM invitations WHERE token_hash IS NOT NULL AND used_at IS NULL;
   ```
   Then issue the links again on the old version. The triggers of 042 and 043 stay; they only delete unused reset links.

## Sessions across the 044 upgrade

Migration 044 (2026-11-16) keeps only a hash of each dashboard session's token, so a copy of the database holds no session
that works.

1. It deletes every session from before it, since those held the plain token and SQLite can't hash them in place. Everybody signs in
   again once. Accounts, API keys, the apps people signed in to (MCP clients) and pending links stay.
2. While old and new servers run side by side, a session made on one gets `401 Invalid session` on the other. Sign in again
   once the round is done. Finish it quickly, for a second reason too: an old server looks a session up as it is stored, so the
   stored hash itself works as the cookie there.
3. **Going back** means restoring the backup. Only if you keep the new database (unsupported, as above), first delete every
   session, since the old version would take a stored hash for a cookie:
   ```sql
   DELETE FROM sessions;
   ```

## Operator entries in the default org's audit log

This is for a hosted gateway that ran a version from before 2026-11-15, and whose default organization has members besides you.

The master key acts in no organization. Those versions filed its changes to the gateway and to accounts under the default one
(`provider.configure`, `provider.reset`, `settings.update`, `links.revoke`, `routes.update`, `routes.reset`, `model.*`,
`user.update`, `user.delete`, `system.transfer_owner`), and the password change of an account that belongs to no organization too
(`account.change_password`). That organization's Owners and Admins read them on the Audit page and in its export. Now they are
filed under none, and only the master key reads them
([management-api.md](management-api.md#audit-log)).

1. Upgrade. Each start in hosted mode moves the master key's old gateway and account entries out of that log, and says how many
   (`audit log: moved the master key's gateway and account entries out of the default org's log`). It moves an entry for one of the
   actions above, `account.change_password` aside, that has no `actor_key_id` and `master-key` as its `actor_label`. In hosted
   mode only the master key takes those actions. Once none are left, a start changes nothing.
2. Its changes to an organization's own objects (a budget, a key, an end user, a member) were always filed under that organization, and
   stay there: its admins keep seeing them.
3. Old `account.change_password` entries of people who belonged to no organization stay in the default one. The entry names the
   person by their address, and nothing in it tells whether they acted in an organization then. To go through them, list the ones whose
   person is no member of the default organization now:
   ```sql
   SELECT id, actor_label, created_at FROM audit_log
   WHERE org_id = '00000000-0000-0000-0000-000000000001'
     AND action = 'account.change_password'
     AND actor_label NOT IN (
       SELECT u.email FROM users u
       JOIN organization_members m ON m.user_id = u.id
       WHERE m.org_id = '00000000-0000-0000-0000-000000000001');
   ```
4. With several servers, one still on the old version files new entries under the default organization. Restart one once every server runs
   the new version: its start moves them.
5. Backups and exports made before the upgrade still hold the entries.

## Provider header tokens in old audit entries

This is for a gateway where a provider's `extra_headers` held a token (`cf-aig-authorization` or `Helicone-Auth`, say), set through
`PUT /v1/admin/providers/{name}` or the dashboard on a version from before 2026-11-14. Headers set in `litegen.yaml` or in
variables never reached the audit log.

Until then the change's `provider.configure` audit entry kept the header values, and the audit log showed them, on its page and in its
export. In hosted mode those entries were filed under the default organization
([above](#operator-entries-in-the-default-orgs-audit-log)), so that organization's Owners and Admins could read the tokens. On a
single-tenant server the audit log's readers can change the providers anyway. Now an entry keeps each header's name, with
`[redacted]` for its value.

1. Upgrade. Migration 027 writes `[redacted]` over the values in the stored entries and changes nothing else.
2. In hosted mode, if the default organization has members besides you, take each such token for known: change it at the gateway or
   vendor, then set the new one with `PUT /v1/admin/providers/{name}`.
3. Backups and exports made before the upgrade still hold the tokens. So do later backups, and the database itself, while
   `encrypt_provider_credentials` is off ([provider credentials at rest](RUNBOOK.md#provider-credentials-at-rest)).
4. With several servers, one still on the old version writes values again. Change provider headers once every server runs the new
   version, or run migration 027 by hand afterwards (`litegen-core/migrations/sqlite/` or `postgres/`,
   `20240101000027_audit_header_values.sql`): it changes only entries that still hold a value.

**The alert webhook** went the same way: each `settings.update` entry kept the whole `alert_webhook_url`, and such an address can carry its
secret in the path (Slack, Discord) or in the host (Pipedream, an AWS Lambda function URL). Now an entry shows `[redacted]`, and
migration 028 rewrites the stored ones; `GET /v1/admin/settings` still shows the whole address. In hosted mode, make a new one at the
receiving service and save it with `PUT /v1/admin/settings`.

**An `api_base` with a sign-in in it** (`https://user:pass@proxy.example/v1`) was shown whole by the provider view and kept whole in
`provider.configure` entries. Now both show `https://[redacted]@proxy.example/v1`, and the same goes for such an address in `options`.
Entries from before still hold them: in hosted mode, change those passwords as in step 2.
