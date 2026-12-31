# When something is wrong

Find what you see in the table, and go to its section: how to be sure, what to do, and how to tell that it is over. How to be told
before a customer does: [alerts](management-api.md#alerts) to Slack, Discord or any address, and [the metrics](monitoring.md).

The examples call the API with the master key: `-H "Authorization: Bearer $LITEGEN__MASTER_KEY"`. On a server with compose,
`docker compose logs litegen` is the log; behind it `| grep <id>` finds all about one request.

| What you see | Go to |
|---|---|
| **Somebody asks why one picture or video failed** | [One request failed](#one-request-failed) |
| Many requests fail; 502 `vendor_error`, 503 `circuit_open`; a `vendor.failing` alert | [High request error rate](#high-request-error-rate), [Provider returning 5xx repeatedly](#provider-returning-5xx-repeatedly) |
| 424 `vendor_rejected` for everybody; a `vendor.key_refused` or `vendor.no_credit` alert | [The gateway's account at a vendor](#the-gateways-account-at-a-vendor-is-refused-or-empty) |
| Videos or 3D models never get done | [Jobs stay pending](#jobs-stay-pending-or-processing) |
| 402 `quota_exceeded` | [Quota exceeded for a key](#quota-exceeded-for-a-key) |
| 402 `budget_exceeded` | [An organization's budget](#an-organizations-generations-answer-402-budget_exceeded) |
| 403 `org_suspended` | [You suspended it](management-api.md#suspending-an-organization), and the message says why |
| 429 `rate_limit_exceeded` | [Rate limit triggering frequently](#rate-limit-triggering-frequently) |
| 503 `server_at_capacity` | [Everybody gets 503](#everybody-gets-503-server_at_capacity) |
| 503 `service_unavailable`, `/health/ready` says `not_ready`, the log names the database | [Database connection errors](#database-connection-errors) |
| `No space left on device`; a `storage.failing` alert | [The disk is full](#the-disk-is-full), or the bucket refuses: the alert and the log name the bucket, and what S3 calls it (`NoSuchBucket`, `SignatureDoesNotMatch`) |
| 410 `files_deleted` | The time to keep it was over, or somebody deleted it: [how long files are kept](storage-access.md#retention-and-deleting) |
| The browser warns of the certificate, or doesn't reach the site | [HTTPS has stopped working](#https-has-stopped-working) |
| **litegen doesn't start** | Its last line says why. With a new version: [migration failures](#migration-failures-on-upgrade), or [go back](upgrading.md#back-to-the-version-before) |
| … `no LITEGEN__MASTER_KEY` | [Refusing to start](#proxy-refuses-to-start-refusing-to-start--no-litegen__master_key) |
| … `the settings saved through its admin API` | [Settings it can't load](#proxy-refuses-to-start-the-settings-saved-through-its-admin-api) |
| … `Files are to go to the bucket …, and there is no key for it` | [A bucket without a key](#refuses-to-start-a-bucket-without-a-key) |
| litegen was killed (`OOMKilled`, signal 9) | [OOM in production](#oom-in-production), then [what a crash leaves](#a-replica-crashed-or-was-killed) |
| The server is gone, or its disk | [The server is lost](#the-server-is-lost) |
| The log says a provider's stored config `can't be applied`, or that vendor keys `can't be opened`; 500 `the key stored for this provider can't be opened any more` | [The secrets key is lost](#litegen__secrets_key-is-lost) |
| The master key may be in the wrong hands | [Changing the master key](#changing-the-master-key) |
| Somebody's account may be in the wrong hands | [Forgot password emails not sending](#forgot-password-emails-not-sending), step 2 |
| Somebody can't sign in | [Locked out](#locked-out-user-cant-log-in), [with GitHub or Google](#oauth-callback-failing), [the Owner](#owner-accidentally-locked-out) |
| A key gives 401 all at once | [Somebody left](#a-key-stopped-working-after-someone-left), [it can't be switched on](#a-key-cant-be-switched-on-again) |
| A receiver gets no webhooks; a `webhook.failing` alert | [Webhook deliveries failing](#webhook-deliveries-failing) |
| The database grows | [What grows, and how to bound it](#database-growing-what-grows-and-how-to-bound-it) |
| Something must be gone for good | [A deleted image's copies](#a-deleted-images-copies), [a deleted organization's files](#a-deleted-orgs-or-apps-files) |

---

## One request failed

**Signals:** Somebody writes that their picture of yesterday afternoon failed, or a program logged an error of litegen's.

1. Ask for an id. Every answer has one in the header `X-Request-Id`, and a failed generation another in the error, `generation_id` (`litegen-img-…`). Without either, the time and the key's name will do.
2. With a generation's id: `GET /v1/logs/{generation_id}` has the model, the vendor, how long it took, what the vendor said, and whose it was: the key, the person, the end user. `GET /v1/logs/{generation_id}/artifact` has what was asked for. On the dashboard: Logs. On a hosted gateway, `GET /v1/spend/logs?id={generation_id}` with the master key says the same, and which organization it was of (on the dashboard too: Logs, signed in with that key); what was asked for is the organization's own to read.
3. Without: `GET /v1/logs?status=failed&from=2026-12-26&to=2026-12-26`, and narrower by `model`, `provider`, `end_user` or `key_id`: `GET /v1/spend/report?group_by=key` has each key's id beside its name. On a hosted gateway, add `org_id` to both. A request that was refused before a vendor was asked (a 400, 401, 402 or 429) has no row there, but a line in litegen's log, with its code: `a request was refused, or failed`.
4. What the code means, and what to tell them: [errors.md](errors.md). `retryable: true` means that the same request may work later. A vendor that turned the prompt down (`vendor_rejected`) won't change its mind.

---

## Jobs stay pending or processing

**Signals:** Videos, 3D models or late pictures never get done; the oldest job (`litegen_jobs_oldest_seconds` of the metrics) grows past what its model takes.

Every five seconds each replica asks the vendors about the jobs that run. A job is given up, failed and refunded after two hours, so none stays for ever.

1. Is it one vendor's? `SELECT provider, model, status, COUNT(*), MIN(created_at) FROM generations WHERE status IN ('pending', 'processing') GROUP BY provider, model, status;` shows it. Then the vendor is slow: look at its status page. A clip can take a quarter of an hour.
2. What does litegen say of one? Search its log for the generation's id. A job that waits says why, at first and then once a minute:
   - the vendor doesn't answer, or can't be asked with this key;
   - its result can't be stored: [the disk](#the-disk-is-full), or a bucket that refuses. It is delivered as soon as the store takes it again;
   - it began on an organization's own key, which was changed or removed since. A key of the same vendor account, stored again, lets it finish.
3. Does nothing move, whatever the vendor? The poller has stopped: `litegen_loop_last_round_timestamp_seconds{loop="poller"}` is more than a minute old, or the log has no line about jobs. Look at [the database](#database-connection-errors), then restart litegen: jobs lose nothing by it.
4. A caller who doesn't want to wait can cancel: `PATCH /v1/generations/{id}` with `{"status": "cancelled"}`. Don't delete rows: a deleted job's price is never given back.

---

## HTTPS has stopped working

**Signals:** Browsers say that the certificate has run out or isn't for this name; or the address doesn't answer, while `curl http://127.0.0.1:4000/health/live` on the server itself does.

Caddy gets the certificate, and a new one about a month before the old one runs out. It tries again for days when that fails, so a certificate that ran out means that something has been wrong for weeks.

1. Its log says what: `docker compose logs caddy` (with `deploy.js`, in `/opt/litegen`: `docker compose --env-file .env -f docker-compose.prod.yml -f docker-compose.web.yml logs web`).
2. The usual reasons: the domain's DNS record points somewhere else; port 80 or 443 is closed, by a firewall in front of the server perhaps (Let's Encrypt asks on port 80 or 443); [the disk is full](#the-disk-is-full); a proxy such as Cloudflare's stands in front and answers instead.
3. Mend it, then `docker compose restart caddy` (or `web`), which tries again at once. Let's Encrypt gives a name five certificates a week: don't delete Caddy's volumes to try again.
4. It is over when `curl -vI https://litegen.example.com/health/live` answers 200, and names a new date.

---

## High request error rate

**Signals:** `failed_requests` rising in `GET /v1/stats`, or `litegen_generations_total{status="failed"}` in the metrics, which have [a rule for it](monitoring.md#rules-and-a-dashboard).

1. Check `GET /v1/stats` — compare `failed_requests` trend over recent windows.
2. Check provider health at `GET /health`. Each provider's `recent` says how many of its requests failed in the last 15 minutes, and `circuits` which models litegen has stopped sending to. A `healthy: false` entry is about the key: `refused` (the vendor turned it down), `no_credit` (the account has to be paid) or `unknown` (it couldn't be asked), and its `message` says why ([Checking a key](provider-config.md#checking-a-key)). The dashboard's Health page shows all of it.
3. See whose and which they are: `GET /v1/spend/report?group_by=provider&status=failed&from=2026-12-26` counts them by vendor, and by `model`, `key` or `org` just as well. `GET /v1/spend/logs?status=failed` lists them, the newest first, with why each failed. On the dashboard: Spend with Status "failed", grouped by any of these.
4. If failures are provider-scoped, see **Provider returning 5xx repeatedly** below.
5. If failures are broad (all providers), check DB connectivity, process memory, and network egress.

---

## Provider returning 5xx repeatedly

**Signals:** Requests failing with 502, then with `503 circuit_open`. The log says `a circuit opens`, with the `provider`, the `model`, how many `failures` there were in a row and the `last_error`. With an alert webhook set, a `vendor.failing` alert says the same. `GET /health` is `degraded` and lists the model under `circuits`. Its `healthy` can still be true: the vendor takes the key, and fails all the same.

1. The circuit breaker trips by itself after consecutive failures, for each model by itself ([gateway-settings.md](gateway-settings.md#the-vendor-timeout-and-the-circuit-breaker)). Requests with nowhere else to go are then answered `503 circuit_open` with `Retry-After`, and the log says of each `a deployment is passed over`. Once the vendor answers again it says `a circuit closes`.
2. Once tripped, traffic automatically falls back to the next deployment of a model's route. A model without a route has none: add one ([gateway-settings.md](gateway-settings.md#model-routes)) if another provider carries the model.
3. Check the provider's own status page to determine if it is a transient outage.
4. If you need to force failover immediately, move the failing deployment to the bottom of the route's chain (or remove it) with `PUT /v1/admin/routes` or the dashboard: every replica picks the change up within 15 seconds, about a second with Redis, with no restart. A route changed in the config file (`litegen.yaml`, or the file `--config` or `LITEGEN_CONFIG_FILE_PATH` names) needs a restart: send `SIGTERM`, which drains in-flight requests first. Never send `SIGHUP`: litegen has no reload, and `SIGHUP` stops it at once, dropping in-flight requests ([configuration.md](configuration.md#what-needs-a-restart)).
5. Re-enable when the provider recovers — the circuit breaker resets automatically after the configured open window elapses.

---

## The gateway's account at a vendor is refused or empty

**Signals:** A `vendor.key_refused` or `vendor.no_credit` [alert](management-api.md#alerts). Requests failing with 424 `vendor_rejected`, whose message on a hosted gateway says that the gateway's account at that vendor can't be used. After a few of them, 503 `circuit_open` for every model of that provider. Organizations with a key of their own there go on being served.

1. `GET /health` with the master key says which key it is: `keys` has each by its label or its last four characters, with what the vendor said of it when it was asked, or to a request in the last five minutes. On a single-tenant gateway there are two places a key can be saved in: an entry with `whose: organization`, and an alert that says `saved under Providers`, are about the dashboard's page Providers, and the others about Gateway → Providers, `.env` and the config file. The log has the vendor's words for every request it failed (`a vendor call failed`, with the `key` and its `trouble`).
2. **Out of credit** (`no_credit`): top the account up at the vendor. Nothing has to be changed in litegen: it tries the key again within five minutes.
3. **Refused** (`refused`): make a new key there and store it where the old one is. Under Providers it takes the old one's place at once. Under Gateway → Providers, or with `PATCH /v1/admin/providers/{name}`, every replica uses it within 15 seconds. One that came from `.env` or the config file is changed there, and litegen restarted; if one is saved on the dashboard as well, on either page, that one is in force, and the start says so. Jobs that run on the old one are asked about on the new one, if it is of the same account.
4. **One model only** (the alert has a `model`): the account needs access to it. OpenAI's picture models want a verified organization, and other vendors have a model switched on in their console.
5. **Until then,** another vendor can serve the same model: [a model route](gateway-settings.md#model-routes) with both, or tell people to ask for its other id ([which vendors have it](providers.md)).
6. It is over when new rows of `GET /v1/logs?provider=<name>` are `completed`. Go by them rather than by `GET /health`: most vendors take a key that they are only asked about, whatever the account can pay, so the report turns good again when a request is served, or five minutes after the last one that was turned down.
7. To be hit less by the next one, give the provider several keys: one that can't be used fails no request that another can serve ([provider-config.md](provider-config.md#api_key-api_keys)).

---

## Quota exceeded for a key

**Signals:** New generations answer 402 `quota_exceeded`. The key still reads, polls and cancels what it made.

1. Fetch the key: `GET /v1/keys/{id}`. Check `tokens_used` vs `token_quota`. `tokens_used` includes the prices its requests in flight hold. Right after a replica crashed, part of it may be held by that replica's requests, which is given back within about two and a half minutes ([a replica crashed or was killed](#a-replica-crashed-or-was-killed)).
2. **Option A — bump quota:** `PATCH /v1/keys/{id}` with `{"token_quota": <new_limit>}`.
3. **Option B — wait:** There is no automatic monthly reset. Quotas are absolute lifetime usage caps; the admin must manually reset `tokens_used` by patching the DB directly or issuing a new key.
4. If the key should not have a cap, set `token_quota` to `null` via `PATCH`.

---

## An organization's generations answer 402 `budget_exceeded`

**Signals:** The message says whose budget it is, what is left of it and what the request needs. "The organization's budget" (or that of the API key, the application, the member or the end user) is one the organization sets itself, and its Owner can raise it. An end user's may also be your default for end users, which the organization can replace with limits for that one. A message about the gateway's budget for the organization, or the gateway's vendor keys, is [yours](management-api.md#what-the-operator-lets-an-organization-use).

1. Read it with the master key: `GET /v1/admin/orgs/{id}/limits`. `spend_usd` is what the organization has used of `max_budget_usd` on the gateway's vendor keys, `budget_reset_at` when it starts again, and `follows_default: true` says that it is the default for every organization. It can be more than the spend reports show: a job that was cancelled, whose result nobody got or whose vendor didn't answer counts here where that vendor may bill you for it, and reads $0 there. litegen logs each (`counts against what the gateway lets this organization use`), with its price and its organization.
2. **To let it go on:** `PUT /v1/admin/orgs/{id}/limits` with a larger `max_budget_usd`, and with the other limits it has, since a `PUT` replaces them all. For everyone who follows the default: Gateway → Settings on the dashboard, "Budget of an organization without limits". By the API, read `GET /v1/admin/settings` and send all of its `settings` back with a larger `default_org_max_budget_usd`: `PUT /v1/admin/settings` clears what it isn't sent, who may open stored files among it. Or `POST /v1/admin/orgs/{id}/limits/reset`, which starts the same budget again with nothing spent.
3. **To leave it as it is:** the organization goes on with a vendor key of its own, which its Owner or an Admin stores under Providers in the dashboard. What runs on that key doesn't count.

---

## A key stopped working after someone left

**Signals:** A key that used to work now gets 401 with "API key is inactive: the person who made it is no longer an active member of its organization". Or an `admin`-scope key now gets 403 on admin routes.

An API key acts for one person, its owner (`owner_user_id`):
- the person who made it, since 2026-11-06. A key made by another key belongs to that key's owner.
- the person who last rotated it, since 2026-11-11. Rotating hands over the only working secret, so `POST /v1/keys/{id}/rotate` from a dashboard session, an OAuth sign-in or a person's key makes that person the owner. A rotation with the master key, or with a key that belongs to the org, keeps the owner the key had.

What that means:
- A key works only while its owner is an active member of the key's org. Removing them from the org, or deactivating their account, ends their keys. Adding them back makes the keys work again.
- A key holds the `admin` scope only while its owner's role in that org could grant it, which means Owner or Admin. If they're demoted to Member, the key keeps `generate` and `read` and loses `admin`. Giving `admin` to such a key with `PATCH /v1/keys/{id}` is refused with 403.
- A key holds the `generate` scope only while its owner's role may start generations, which means Owner, Admin or Member. If they're made a Viewer, the key keeps only `read`: its generations, quotes, status reads, cancels and deletes get 403 `forbidden_scope`, and on `/mcp` it lists no tool that starts or changes a generation. A key that held only `generate` then gets 403 everywhere until they're a Member again.
- A key reads what its owner may read. While they're a Member or a Viewer it finds only what they made, signed in or with any key of theirs. So a service that suddenly shows fewer generations, or gets 403 `forbidden_permission` for one it used to open, may have the key of somebody who was an Admin: give it one of an Owner's or an Admin's ([more](management-api.md#whose-requests-a-key-reads)).
- A key's spend counts against its owner's member budget, so a rotated key's spend moves to whoever rotated it.

Keys made with the master key belong to the deployment, not to a person, so nobody leaving affects them. A hosted key with no org (none is made today) is refused.

To list every key that stopped because its owner left, and for keys and rotations from before November 2026: [the query, and what to do](upgrading.md#keys-whose-owner-has-left).

To get a service going again:

1. Find who owns the key: `GET /v1/keys?q=<its name>` with the master key shows its `owner`, whose `email` is null once they are gone. On the dashboard: API keys.
2. Make a replacement for the service that used it:
   - Single-tenant: make it with the master key (`POST /v1/keys` with `Authorization: Bearer <master-key>`), so it belongs to the deployment.
   - Hosted: an Owner or Admin of the org makes it, so it belongs to them.
3. Switch the service to the new key, then revoke the old one with `DELETE /v1/keys/{id}`.

---

## A key can't be switched on again

**Signals:** Unblocking a key answers 409 `key_revoked` or 403 `blocked_by_another`.

1. See which it is: `GET /v1/keys/{id}` answers `status` (`active`, `blocked`, `expired`, `revoked`) and `revoked_at`.
2. **Revoked** is for good. Make a new key (`POST /v1/keys`) and give it to whoever used the old one.
3. **Blocked by somebody else.** The person the key belongs to can't lift it, unless they are its org's Owner. The Owner, another Admin of the org or the master key can: `POST /v1/keys/{id}/unblock`. The audit log says who blocked it (`key.block`).

After the upgrade that told the two apart (migration 046), [list what it made of the keys that were off](upgrading.md#keys-that-were-revoked).

---

## The default organization or application is gone (single-tenant)

**Signals:** In single-tenant mode, making a key, inviting someone or generating with the master key answers 500, or people who sign in belong to no organization. The log names a foreign key.

A single-tenant deployment runs on one organization and one application, made by its first migration. Deleting them is refused now (409 `cannot_delete_default_org`, `cannot_delete_default_app`), but earlier versions allowed it. The rows can be put back; what the delete took with them (keys, generations, budgets) can't, so restore a backup if you need it.

1. Put the two rows back, on SQLite or Postgres:

```sql
INSERT INTO organizations (id, name, slug) VALUES ('00000000-0000-0000-0000-000000000001', 'Default', 'default') ON CONFLICT DO NOTHING;
INSERT INTO applications (id, org_id, name, slug) VALUES ('00000000-0000-0000-0000-000000000002', '00000000-0000-0000-0000-000000000001', 'Default', 'default') ON CONFLICT DO NOTHING;
```

2. If the organization was gone, nobody belongs to it. Give each person who should have access their membership back, with their account's own role, the Owner's first:

```sql
INSERT INTO organization_members (org_id, user_id, role)
SELECT '00000000-0000-0000-0000-000000000001', id, role FROM users
WHERE is_active AND email IN ('owner@example.com', 'someone@example.com') ON CONFLICT DO NOTHING;
```

3. Make new API keys (`POST /v1/keys`): the old ones went with the organization.

---

## Rate limit triggering frequently

**Signals:** Clients receiving 429; `requests_per_minute` near or above key's `rpm_limit` in `/v1/stats`.

1. Check the key's `rpm_limit` at `GET /v1/keys/{id}`. It counts all that the key sends, lists and quotes included, but not the questions how a job is doing: those may come ten times as often. A 429 that says "Too many questions about jobs" is a client that asks without a pause.
2. **Option A — raise the limit:** `PATCH /v1/keys/{id}` with `{"rpm_limit": <higher_value>}`.
3. **Option B — multi-key fan-out:** Create additional keys and distribute load across them client-side; the proxy will round-robin provider API keys but the per-key RPM window applies to the single LiteGen key used.
4. Without Redis, rate limiting state is in-process memory: each instance counts for itself, and a restart resets its counts. With `LITEGEN_REDIS_URL` set, all instances draw from the same limits through Redis, and restarting litegen resets nothing. While Redis can't be reached, each instance counts for itself again, or answers 503 `rate_limit_unverifiable` if `LITEGEN_FAIL_CLOSED_RATE_LIMIT_ENFORCEMENT` is on. A Redis that keeps answering slowly (250 ms or more a call, `LITEGEN_REDIS_SLOW_CALL_MS`) counts as unreachable too, and so does one that answers `READONLY`, `LOADING` or `MASTERDOWN` (after a failover, during a restart): the log's "Redis answered slowly" warning or the error it names says which. See [scaling.md](scaling.md).

---

## Webhook deliveries failing

**Signals:** Video completions not reaching the subscriber; `success: false` entries in `/v1/keys/{id}/webhook-deliveries`.

1. Fetch delivery history: `GET /v1/keys/{id}/webhook-deliveries`. Check `error_message` and `status_code`.
2. Verify the receiver endpoint is up and returns 2xx for POST requests.
3. Check for signature verification issues: the receiver has to key the HMAC-SHA256 with the SHA-256 of the API key in hex (what the database keeps as `key_hash`), not with the API key itself, and take it over the raw body. [management-api.md](management-api.md#checking-that-a-webhook-came-from-litegen) has the recipe, and both SDKs a function for it.
4. A failed attempt is retried after 10 s, 30 s, 1, 2, 5, 10 and 30 min, then 1, 2, 4, 8 and 8 h: 13 attempts, the last about 24 hours after the first. A network error, a timeout and any answer but a 2xx are all retried, except `410 Gone`, which ends the delivery at once. After the last attempt the delivery is `failed`. A delivery's log lines (`Dispatching webhook`, `Webhook non-2xx response`, `Webhook request error`, `Webhook delivered`, `Webhook delivery failed after all retries`, `Webhook delivery failed: the endpoint answered 410 Gone, so it is not retried`, `Webhook delivery failed: it can't be sent`, `Webhook not sent again: an attempt at this job's webhook was already answered 2xx`) name its `generation_id` and its `delivery_id`, the id the receiver got in `X-Litegen-Delivery-Id`.
5. Deliveries wait in the database (`webhook_outbox`, migrations 029, 032 and 050: a row with an `event` is an [alert](management-api.md#alerts) to `alert_webhook_url`, with no key and no generation), not in memory: a crash, a kill or a restart loses none. The replica that ended a job sends its first attempt once the job is settled; any replica sends one whose replica died first 30 seconds after the job ended, sends the retries when they are due, and takes over a dead replica's within a minute. See the ones still waiting, and the ones given up, of a key:

   ```sql
   SELECT id, generation_id, status, attempts, next_attempt_at, last_status_code, last_error
   FROM webhook_outbox
   WHERE key_id = '<key id>' AND status IN ('pending', 'failed')
   ORDER BY created_at DESC;
   ```

   A `pending` one is sent again at `next_attempt_at`. A `failed` one is done; a `last_error` with no `last_status_code` says why nothing could be sent (the key's `webhook_url` was cleared, the generation is gone, or the address is one the key may not reach). Unless its generation or key is gone, step 1's list shows the same reason, as an attempt with no `status_code` under its `delivery_id`. To send one that ended (`failed`, or `delivered` to a receiver that lost it) again from the start, once the receiver is back, ask for it with the key's credentials: `POST /v1/keys/{id}/webhook-deliveries/{delivery_id}/redeliver` (the `delivery_id` of step 1's rows). It answers `202` with the delivery's state, and a replica sends it within a second under the same delivery id, numbered from attempt 1 again. It answers `409 delivery_pending` while the delivery is still being sent and `429 redeliver_too_soon` within a minute of its last redeliver ([management-api.md](management-api.md#key-webhooks)). For many at once, the same in SQL:

   ```sql
   -- Postgres
   UPDATE webhook_outbox SET status = 'pending', attempts = 0, next_attempt_at = now(), finished_at = NULL,
          last_status_code = NULL, last_error = NULL, redelivered_at = now()
   WHERE key_id = '<key id>' AND status = 'failed';
   -- SQLite
   UPDATE webhook_outbox SET status = 'pending', attempts = 0, next_attempt_at = strftime('%Y-%m-%d %H:%M:%f', 'now'), finished_at = NULL,
          last_status_code = NULL, last_error = NULL, redelivered_at = strftime('%Y-%m-%d %H:%M:%f', 'now')
   WHERE key_id = '<key id>' AND status = 'failed';
   ```

   Setting `redelivered_at` matters: without it a delivery whose job's webhook was answered 2xx once is marked `delivered` again without a request (see the rolling upgrade below).

   A warning `no outbox delivery was recorded for a terminal webhook` means the database lacks the trigger `webhook_outbox_on_terminal` (restored from a dump without it, for instance). Those webhooks go out from memory, as before migration 029, and a crash or a stop can lose them. Re-create the trigger with the last statements of `litegen-core/migrations/<backend>/20240101000032_webhook_outbox_grace.sql` (on Postgres, the function, then the trigger).

   **The log is kept until you set a number.** `webhooks.log_retention_days` is 0 unless set, which keeps every delivery and attempt row for good. Once it is set, the hourly retention sweep deletes a delivery that ended, and each attempt row, that many days after it ended or was made, on the database's clock; a delivery still being sent is never deleted. Step 1's list then shows nothing older, and an older delivery can't be redelivered (404).

   **During a rolling upgrade** from a version before the outbox (before migration 029, dfdfda7 and earlier), the old replicas still send their jobs' webhooks from memory, with no `X-Litegen-Delivery-Id`, while the upgraded replicas' migrations already record every job's delivery, the old replicas' too. An upgraded replica sends such a delivery 30 seconds after its job ended, unless an attempt at that job's webhook was answered 2xx by then: it checks `webhook_deliveries` first and marks the delivery `delivered` with no request (`last_error` says so). So until the last old replica stops, a receiver can get one job's webhook twice, once without a delivery id and once with one, when the old replica's first attempts failed or took longer than 30 seconds. Tell receivers to drop a repeat by generation id and status for the length of the upgrade; after it, the delivery id is enough.
6. Don't resubmit a job to get its webhook again: the new job is billed too, and the outcome is already on the first one. A receiver that was down catches up by polling `GET /v1/generations/{id}` (or `GET /v1/videos/{id}`, `GET /v1/models3d/{id}`) for each id it missed: the ids its own submits returned, or the `generation_id` of the failed rows from step 1. `POST /v1/keys/{id}/test-webhook` only tests the endpoint: it sends one synthetic delivery, signed like a job's webhook, reports the answer and resends nothing.

---

## A deleted org's or app's files

**Signals:** an org or an app was deleted and you want to know its files are gone from litegen's store; or the log says `could not delete a file; it is tried again`.

1. Deleting an org or an app (`DELETE /v1/orgs/{id}`, `DELETE /v1/apps/{app_id}`) records each file litegen kept for it in `tenant_file_deletions` (migration 031), in the transaction that deletes its rows: once the delete has answered, a crash, a stop or a store that is down can't lose them. The replica that deleted it starts at once, and every replica takes the due ones every minute (4 at a time, each held for 5 minutes, and four deletes of up to a minute each end within that hold, so two replicas never take one at once). A file deleted is its row deleted, so no row left in step 2 means every deleted org's and app's files are gone. Files in an app's own bucket are the customer's and stay. A job that was still delivering when its org or app was deleted stores its files, then finds its row gone: what it stored is recorded here too (log line `a job finished after its org or app was deleted: its files are recorded for deletion`). An image request still running at the delete answers its caller, then removes the rows it wrote after the delete (its generation and request-log rows) and records the files it kept. What it cost is added to [what stays of a deleted application](management-api.md#what-stays-of-a-deleted-application). Every other request removes its rows the same way (its log row, spend tags and artifact): a segmentation, or a request that failed, still answers; a video or 3D job submitted at the delete is cancelled at its vendor and fails with `generation_record_failed`, and a late image ([async-images.md](async-images.md)) answers the `504 vendor_timeout` of a job litegen couldn't record, with no `generation_id`. The delete takes its requests' spend tags too, and on Postgres a tag references its log row (migration 037), so a tag written while the delete runs goes with that row or is refused. The delete itself runs to its end even when its caller hangs up (a proxy's read timeout included): ask again, and a 404 means it went through.
2. See what is left. `scope` is `org` or `app`, and `tenant_id` the deleted org's or app's id; `generation` is a file stored for a job that ended without it (a cancel, say), and `tenant_id` the job's app:

   ```sql
   SELECT scope, tenant_id, COUNT(*) AS files, MAX(attempts) AS attempts,
          MIN(next_attempt_at) AS next_attempt, MAX(last_error) AS last_error
   FROM tenant_file_deletions
   WHERE attempts > 0 OR next_attempt_at <= CURRENT_TIMESTAMP
   GROUP BY scope, tenant_id;
   ```

   The rows this leaves out are not leftovers: their time hasn't come. They are the [uploads](uploads.md) of apps that stand, each waiting to be deleted 24 hours after it was sent (`size_bytes` is what it holds of its app's 2 GiB), and the reference images published for a vendor (`scope` `platform`, `generation_id` `reference`), deleted when their hour is over.

3. A row whose `attempts` is above 1 failed before; `last_error` says why (the store's answer, or `the delete took more than 60 s`). It is tried again at `next_attempt_at`: a minute after its first failure, then 2, 4, 8 minutes and so on, up to every 6 hours, for as long as it takes. Once the store is fixed (its credentials, the bucket's policy, the endpoint), make them due now, and a replica deletes them within a minute:

   ```sql
   -- Those that failed before: never the uploads still in use.
   -- Postgres
   UPDATE tenant_file_deletions SET next_attempt_at = now() WHERE attempts > 0;
   -- SQLite
   UPDATE tenant_file_deletions SET next_attempt_at = strftime('%Y-%m-%d %H:%M:%f', 'now') WHERE attempts > 0;
   ```

4. A file litegen finds in none of its stores is let go: nothing is deleted, and its row goes. That is a file in a deleted app's own bucket, or one of a store litegen no longer uses. A change of address loses no file: `store` and `object_key` say where each one is (`local`, or `s3:` with the bucket's host and name), and one recorded without them, before migration 047, is found by its name under `litegen/`.
5. After an upgrade past migration 047, with an S3 bucket: [leftovers in it, once](upgrading.md#leftovers-in-an-s3-bucket).

---

## A deleted image's copies

**Signals:** a customer deleted an image (`DELETE /v1/generations/{id}`) or relies on an app's `retention_days`, and you want to show no copy of it is left in litegen.

1. Deleting a generation removes its artifact from the request log, and the artifacts of the cache hits it answered (they name it, `output_kind` `generation`, and carry its prompt and params); every log row stays, as the billing record. Retention clears the artifact's output (`output_kind` `deleted`, no `output_value`) and keeps its prompt and params; it clears the copy before it marks the row, so a failure leaves the row due for the next sweep. A cache hit's artifact never holds the image. Migration 040 cleared the copies left before the upgrade. This lists any copy still there; expect none:

   ```sql
   SELECT a.request_id, a.output_kind, g.files_deleted_reason, g.files_deleted_at
   FROM request_artifacts a JOIN generations g ON g.id = a.request_id
   WHERE g.files_deleted_at IS NOT NULL AND a.output_kind IN ('b64', 'url');
   ```

   A row with `files_deleted_reason` `local_store` is no fault: nobody set a retention, litegen's own disk let the file go after its 7 days, and what the log has of it, a link to that file or an older version's copy, stays until `logs` says otherwise. Whoever asks for the link is told `deleted`. A `retention_days` clears it once it is due. A row with `files_deleted_reason` `deleted` is a delete that answered 500 or 503 (`the files are deleted, but the request could not be removed`): send the same `DELETE` again. To clear every row the query lists at once, run migration 040's statement (`litegen-core/migrations/*/20240101000040_artifact_outputs_of_deleted_files.sql`).
2. The image cache needs nothing: a hit for a generation whose files are deleted, or whose row is gone, is dropped from the cache and answered by the vendor, never served. Copies can still sit in memory, never served: a replica that hasn't looked that request up since the delete keeps its own copy, and so does the shared tier when Redis couldn't be reached to drop it. Each goes at the next lookup of that request, or at the end of the answer's time to live (the gateway's `cache_ttl_seconds`, or its route's) at the latest. `DELETE /v1/cache` drops every cached answer on every replica at once.
3. An `Idempotency-Key`'s record names the file of a kept image, and answers 410 `files_deleted` once that is gone. It holds the image itself, and brings it back for 24 hours, only where the request kept nothing (`X-Litegen-Keep-Outputs: false`, or an app that keeps nothing), or where an earlier version answered it. Records go within an hour after their day. To drop those of one generation sooner (the answer is stored as its JSON, which holds the generation's id):

   ```sql
   -- Postgres
   DELETE FROM idempotency_keys WHERE position(convert_to('"litegen-img-…"', 'UTF8') IN response_body) > 0;
   -- SQLite
   DELETE FROM idempotency_keys WHERE instr(CAST(response_body AS TEXT), '"litegen-img-…"') > 0;
   ```
4. After an upgrade past migration 047, with a bucket: [second copies that lie there, once](upgrading.md#leftovers-in-an-s3-bucket).

---

## Database connection errors

**Signals:** Every request that needs the database answers 503 `service_unavailable`, whoever sends it: within half a minute at first, and at once when the database has been away for longer. `/health/ready` says `not_ready` with `"db": false`. The log says `the database doesn't answer: whoever asks is turned away for now`, at most once a minute, with the `error`. litegen goes on by itself once the database is back: it needs no restart.

Where lists and reports are answered, and only what changes something gets the 503, the database takes no writes: see step 7.

1. Verify `LITEGEN__DATABASE_URL` (or `LITEGEN_DATABASE_URL`, the parts, or `database_url` in the config file) is set correctly. With none, the database is `data/litegen.db` in the working directory (`/app/data/litegen.db` in the Docker image). For SQLite, the file and its directory must be writable by the user litegen runs as; a SQLite database litegen can't open, or can't write when its migrations run, stops it at startup with an error that names the file.
2. For Postgres, confirm network reachability from the LiteGen host/container to the DB host.
3. Each replica has a pool of **10 database connections**. A request waits up to 30 seconds for a free one, then fails with `pool timed out while waiting for an open connection` in the log. When that comes up with the database healthy, look for slow statements or locks (step 5). If there are none, give each replica more connections (`LITEGEN_DATABASE_MAX_CONNECTIONS`, [scaling.md](scaling.md#database-postgres)), as far as the server's own limit goes. `too many clients already` in the log says that all replicas together are past it: lower the number. After a restart of Postgres, one statement may fail with `Connection reset by peer` or `terminating connection due to administrator command`; litegen then looks at its other connections before it uses them. `a connection to Postgres hasn't answered for 15 s, and the server isn't at work for it` says that something between the two dropped it without a word: a failover, or a firewall that ends idle connections. litegen has replaced it by then ([more](scaling.md#when-the-server-falls-silent)); if it says so again and again with the database healthy, look at what stands between them. `no connection could be made` is followed by what stood in the way: `password authentication failed`, or `unexpected response from SSLRequest: 0x00` where a balancer or a tunnel takes connections with no Postgres behind it.
4. If using Docker, confirm the `db` service in `docker-compose.yml` is healthy before the app container starts (`depends_on: db: condition: service_healthy`).
5. On Postgres, `canceling statement due to statement timeout` means a statement ran longer than 5 minutes, and `canceling statement due to lock timeout` that it waited longer than 30 seconds for a row or table another transaction held ([statement and lock timeouts](scaling.md#statement-and-lock-timeouts)). For a lock, find the holder: `SELECT pid, state, xact_start, query FROM pg_stat_activity WHERE pid = ANY(pg_blocking_pids(<waiting pid>))`. It is usually a migration on another replica, or a transaction left open in a SQL console. Deleting an org or an app runs without the statement limit, however many rows it has, so it never fails this way; it can still wait 30 seconds for a lock and fail, and is safe to try again (nothing is deleted unless all of it is). A request of that org or app that writes its row while the delete runs (its log row, say) no longer fails it with `violates foreign key constraint`: the delete starts again, up to 5 times, and takes that row too.
6. A billed request whose charge couldn't be written tries again after a few seconds, then every 30 seconds until it lands, its reservation held meanwhile. Each failure logs `a settlement failed again` with its count (`failures`) and the key or limits row (`on`). A stop cuts the retries still going at the end of its grace (counted in `the stop's tracked work … was still running`); the sweep then gives their reservations back, so those requests are charged nothing. `a failed settlement's reservation record is gone ... X USD may be uncharged` names one that may not have been charged. Nothing to repair: reservations left behind are given back by the sweep ([a replica crashed or was killed](#a-replica-crashed-or-was-killed)).
7. `Postgres takes no writes just now`, or `cannot execute INSERT in a read-only transaction`: `SHOW transaction_read_only` says `on` there. A managed Postgres sets itself so when its disk is nearly full (`default_transaction_read_only`): give it room, and litegen writes again within seconds. Or litegen's address leads to a standby: after a failover it follows as soon as the name does ([more](scaling.md#when-the-server-is-away-or-takes-no-writes)). On SQLite the same is `attempt to write a readonly database`: a disk that the system has mounted read-only, or a file whose owner has changed.
8. Don't restart litegen while the database can't be written: what vendors made meanwhile, and can't be written down yet, is in its memory. It is there within half a minute of the database taking writes again. The log names each: `a request that was made can't be logged just now` (its `request_id` and `cost_usd`), `an image result can't be recorded just now` (its `generation_id`), and `a vendor has taken a job that can't be recorded just now` (its `generation_id`, `provider`, `vendor_job_id` and `cost_usd`). A stop waits for them for its grace. What can't be written by then is lost: the pictures are with their callers, the vendors bill both, and the reports lack them.

---

## OOM in production

**Signals:** Container OOM-killed; process exits with signal 9.

1. Look at the line that begins with `memory:` in litegen's log, near its start. It says how much memory litegen found it may use, and what it made of it. On Linux that is the limit of its container, or what the machine has. If another program needs a good part of the machine, such as a database beside litegen, give litegen's container a limit of its own (`mem_limit` in `docker-compose.yml`): 1 GB is enough to start with. If a limit is there and the line doesn't show it, litegen can't see it, and every number below is for a large machine: set `backpressure.memory_mb` yourself.
2. Requests are the largest part, and `backpressure.memory_mb` bounds what they hold together: unset, a quarter of the memory ([Memory](gateway-settings.md#memory)). Past it litegen answers `503 server_at_capacity` instead of taking more. What takes memory, and the most of it:

   | What | At 2 GB | From 38 GB up |
   |---|---|---|
   | The API's request bodies, the files they name, and what their vendors are sent of pictures, clips and meshes | 355 MB | 6711 MB |
   | MCP's messages and the files MCP reads (not with `mcp.enabled: false`) | 57 MB | 1074 MB |
   | Bodies shown to hooks (only with hooks; the others then have less) | 207 MB | 3942 MB, and 6711 MB from 65 GB up |
   | Long lists whose callers have yet to read them. Beside it the answers of generations, images inline among them, may take three times as much until they are read | 89 MB | 1678 MB |
   | Partial edits, segmentations and 3D files together: what doesn't fit waits its turn | 1 GB | half the memory |
   | One of them at its largest, which then runs alone | 1 GB, for a picture of 41 megapixels or a 3D file of 76 MB: nobody may send a larger one | 1.6 GB for a picture of 67 megapixels, 1.8 GB for a 3D file of 128 MiB, and more for one with more in it than its size says ([Memory](gateway-settings.md#memory)) |
   | 3D files on their way into the converter, and as much for converted ones until they are downloaded | 125 MB each | 268 MB each with two cores, up to 1 GB with eight |
   | Lists, a log's artifact and the first rows of an export, while they are made: 4 at once | 5 to 20 MB each, and up to 50 MB for 10,000 keys whose names and webhook addresses are as long as they may be | the same |
   | Signing in: one password check per core, 2 to 4 at once | 64 MiB each | the same |

   Still too much? Set `backpressure.memory_mb` lower than the line in the log says. `max_in_flight` is how many requests run at once, not what they hold: one that waits for its vendor takes about 100 KB.
3. The generation cache (moka, when `cache.enabled`) is bounded by `cache.max_items` (default 10,000 answers) and by `cache.max_bytes` (default 256 MiB, or `cache_max_bytes` set live in the gateway settings), whichever is reached first. A full cache at its defaults takes about half of a 512 MB container, so `cache.max_bytes` is the knob to lower.
4. Enable `RUST_LOG=debug` briefly to look for allocation-heavy paths, then revert.

---

## Everybody gets 503 `server_at_capacity`

**Signals:** Requests with a body answer `503 server_at_capacity`, whoever sends them. The log warns, once a minute, `no room for more request bodies` or `no room for more files that requests name`, with how much is held. A line that names something else means that only those are refused: `MCP messages`, `files that MCP tools read`, `request bodies for hooks`, `3D files to convert` or `converted 3D files` (not downloaded yet). `a list had no turn in time` means lists alone: litegen makes four at once ([server limits](gateway-settings.md#server-limits-set-at-startup)), and one waited half a minute for them. A list that takes that long waits for the database, so look there first: its processor, its disk, and how many rows the log tables hold ([retention](management-api.md#spend)). (It waits for nothing else but AWS, two seconds at most, where an app's bucket is reached through a role.) `a large answer wasn't sent, or not to its end` means lists alone too, or somebody who doesn't read what they asked for: large ones that nobody has read yet take all of their room ([server limits](gateway-settings.md#server-limits-set-at-startup)).

1. All slots (`backpressure.max_in_flight`) are taken, or the memory for bodies and files is. Both are shared by every organization: a few requests that name many large files can hold the files' room until their vendor has answered.
2. See who is sending: `GET /v1/spend/report?group_by=org&from=<today>` with the master key counts every organization's requests, and `group_by=key` those of each key. Quotes aren't among them, but a request whose files take more than 20 s to come is in the log with its organization and key: `the files that a request names were slow to come`. Hold an organization back with the master key: `PUT /v1/admin/orgs/{id}/limits` with a `max_parallel_requests` (what it may have in flight at once, quotes that read a clip among them) or an `rpm_limit` (its generations). Its Owner can't lift that ([what the operator lets an organization use](management-api.md#what-the-operator-lets-an-organization-use)). A `PUT` replaces all of these limits, so read them first (`GET`) and send its budget along. Revoking a key with the master key (`DELETE /v1/keys/{id}`) is for good.
3. If it is honest traffic: where the log says there is no room, it is the memory. Give litegen more of it (requests get a quarter), or set `backpressure.memory_mb` higher ([OOM in production](#oom-in-production)). Where it says nothing, all slots are taken: raise `max_in_flight`, since a request that waits for its vendor holds about 100 KB. Or run more replicas ([scaling.md](scaling.md)).

---

## Graceful shutdown not happening

**Signals:** In-flight requests are dropped on deploy/restart; video poller leaves orphaned jobs.

1. Verify SIGTERM is reaching the process and not being swallowed by a shell wrapper (`exec` in entrypoint, not `sh -c`). SIGTERM and ctrl-c (SIGINT) both start the graceful stop; Docker sends SIGTERM unless the image sets another `STOPSIGNAL`.
2. What a stop does, in order:
   - `GET /health/ready` answers 503 from the signal on. With `server.drain_delay_secs` set (0 by default), litegen goes on serving for that long first, new connections too, so a load balancer has sent its requests elsewhere by the time this replica refuses any ([scaling.md](scaling.md)). The stop begins after it;
   - litegen stops accepting connections, closes idle keep-alive connections at once, and starts no new poller round or row;
   - open requests and the poller's current rows get the shutdown grace, `server.shutdown_grace_secs` (unset: the effective vendor timeout + 30 s, 150 s by default), counted from the signal, or from the end of the drain delay;
   - whatever is still running when the grace ends is cut: the requests' connections are closed, and the rows are polled again by another replica, or by this one after its restart;
   - this replica's poll claims are given back (at most 5 s), so other replicas take its rows at their next round;
   - the webhook dispatcher claims no more deliveries. The attempts already sending get what is left of the grace; every other delivery stays due in the database, for another replica or for this one after its restart, and this replica's claims on the deliveries it isn't sending are given back (at most 5 s). An attempt still sending when the grace ends keeps its claim and is cut with the process; another replica sends its delivery again once that claim lapses (60 s), never while it may still be on the wire (at least once). A crash or a `SIGKILL` loses no webhook either: the deliveries it held pass to another replica once their claims lapse (60 s);
   - the worker that deletes deleted orgs' and apps' files claims no more. The files it held are due again for another replica, or for this one after its restart, once their 5-minute hold passes; one cut mid-delete is simply deleted again ([a deleted org's or app's files](#a-deleted-orgs-or-apps-files));
   - a billed request still running when the grace ends (its client's connection is closed, but the request runs in a task of its own) is cut too, while litegen still runs, so what it reserved on its key's quota and its budgets is given back before litegen exits: at most 5 s past the grace, beside the steps above. A client's poll that is still delivering its finished job is cut the same way, and another replica delivers the job. A video or 3D submit that has its vendor's answer finishes its row and its charge first. A cut request whose vendor had already taken its job leaves that job running at the vendor with no row ([a replica crashed or was killed](#a-replica-crashed-or-was-killed), item 4);
   - with `OTEL_EXPORTER_OTLP_ENDPOINT` set, the traces not sent yet go out (at most 3 s);
   - `LiteGen proxy stopped`.
3. Give litegen that long before the orchestrator kills it: set its grace to `server.drain_delay_secs` + `server.shutdown_grace_secs` + 15 s (Compose `stop_grace_period`, Kubernetes `terminationGracePeriodSeconds`), or lower `server.shutdown_grace_secs` to fit. Docker's default is 10 s and Kubernetes' 30 s; the shipped compose files set `stop_grace_period: 165s`.
4. Check the logs, in order: with a drain delay, `received the stop signal: /health/ready answers 503, and litegen goes on serving`; `received the stop signal, shutting down gracefully`; then either `every connection finished; waiting for the poller's current rows` or `the shutdown grace ran out: cut N connections with their requests`; `the shutdown grace ran out while the poller was polling` if the poller was cut; `released this replica's poll claims`; `released this replica's webhook delivery claims` (`freed`, and `kept` for attempts still sending); `the shutdown grace ran out with webhook attempts still sending` (with their count and generation ids) if attempts were cut; `the shutdown grace ran out with billed requests still running` (with their count) if requests were cut, and `the stop's tracked work … was still running 5 s after the grace` if some releases or writes didn't finish (a sweep gives back the reservations they held, [a replica crashed or was killed](#a-replica-crashed-or-was-killed)), or a change somebody was making: that one may be made by half, so look at what the audit log has last, and at the thing itself; `LiteGen proxy stopped`. A log that ends after the first line means the orchestrator killed litegen before its grace ended.

---

## A replica crashed or was killed

**Signals:** litegen's log ends without `LiteGen proxy stopped`: an OOM kill, a `SIGKILL` or a `SIGHUP` (which stops litegen at once, with no drain), a lost node, or an orchestrator that killed it before its grace ended. Right after, keys and budgets read as spent on nothing (`tokens_used`, `spend_usd`), and a retry with the same `Idempotency-Key` answers 409 `idempotency_request_in_progress`.

What a crash leaves, and how each part heals by itself:

1. **What its billed requests reserved.** A billed request holds its price on its key's quota and on each budget it counts against until it settles. Each hold is recorded in `reservations` (migration 030) with a lease that the request's replica renews every 20 seconds. After a crash nobody renews them: two minutes later their leases have lapsed, and the next sweep gives the amounts back and deletes the records. Every replica sweeps every 20 seconds and as it starts, so with one replica, its restart sweeps them once their leases lapse. All told, within about two and a half minutes of the crash. Nothing is given back earlier, at a start or otherwise, because another replica's requests may still be running. To see what is held now, and by which replica:

   ```sql
   SELECT holder, target, entity_type, entity_id, amount, expires_at FROM reservations ORDER BY expires_at;
   ```

   A `target` of `api_key` is that key's `tokens_used`, and `limits` the `spend_usd` of the `entity_limits` row (`entity_type`, `entity_id`). Don't delete records by hand: a deleted record's amount is never given back.
2. **Their `Idempotency-Key`s.** A key in progress is held with the same 2-minute lease. Once it lapses, the client's retry runs, as a new request: the dead request's outcome is unknown, and its vendor may have run it. A key recorded before migration 030 has no lease, and its retry waits out 15 minutes from the first request.
3. **Its claims** on jobs, webhook deliveries and deleted tenants' files pass to the other replicas once they lapse: 30 seconds, 60 seconds and 5 minutes ([Graceful shutdown not happening](#graceful-shutdown-not-happening)). A finished job whose files it was storing waits 3 minutes, for the lease on its delivery.
4. **A vendor job with no generation row.** A video or 3D submit, or an image that turned late ([async-images.md](async-images.md)), gets its generation row and its request-log row in one transaction, as soon as its vendor has answered. A crash after the vendor took the job and before that write leaves the job running, and billing, at the vendor (on the gateway's account, or on the org's own key), where litegen can neither poll, deliver nor cancel it. Its caller isn't charged (its reservation is given back as in item 1), never learned a generation id, and retries as a new job. The window is that one write, milliseconds long unless the database can't be written, and a graceful stop waits for it: it runs in a task of its own. To find such jobs, compare the vendor's own list of jobs from the minutes before the crash with the `provider_job_id`s of the generations made then, and cancel strays in the vendor's console. Writing the row before the vendor call would leave only the write of the job id in the window, but litegen mints a generation's id, and on a model route learns which deployment (provider and account) took the job, only once the vendor has answered.
5. **A crash between a submit's row and its charge**, one database write: the job is kept and delivered, but the sweep gives its reservation back instead of charging it, so it costs its caller nothing, and if it fails later, its refund credits its price once more.

---

## Migration failures on upgrade

**Signals:** Process fails to start; logs show `sqlx migrate` error or checksum mismatch.

1. Connect to the DB and inspect the `_sqlx_migrations` table (on SQLite and Postgres alike) for applied migrations and their checksums.
2. **Never edit migration files retroactively.** If a migration was applied and you need a correction, write a new migration file with the fix.
3. If the migration was not yet applied (e.g., new deployment), check that the binary is the version you meant to deploy: the migrations are built into it (`sqlx::migrate!`), so no migration files need to sit beside it, and a binary only knows the migrations it was built with.
4. **Rolling back means restoring the database backup taken before the upgrade** (`deploy.js` takes one at every deploy: [Rolling a deploy back](#rolling-a-deploy-back)). A binary refuses to start on a database that has applied a migration it doesn't contain (`a newer litegen has used this database: it has migration …`), so an older version won't start on an upgraded database. Restoring the backup loses what changed since the upgrade. The same goes for a rolling upgrade: an old replica keeps running, but once a new one has migrated, an old one that stops can't start again. Finish the rollout, or restore.
5. **A large database on Postgres:** build the indexes that an upgrade adds yourself beforehand, so that nobody waits for them ([which, and how](upgrading.md#large-tables-on-postgres)).
6. **After a rolling upgrade from a version before migration 046:** [a few statements](upgrading.md#after-the-last-old-server-has-stopped), once the last old replica has stopped.
7. **`this Postgres database already holds another application's tables`.** The first start on a database refuses one that isn't empty, before it changes anything ([scaling.md](scaling.md#database-postgres)). Name an empty database in `LITEGEN_DATABASE_URL`.

---

## Rolling a deploy back

**Signals:** `node deploy.js proxy` ended with `proxy failed its /health/live check`, or the new version misbehaves, on a server deployed with `deploy.js`. A deploy that stopped before it started the new version left the server as it was: there is nothing to roll back.

An older version won't start on a database the new one has migrated. So going back takes the database, the files the stack ran with and the image they name, all from before. A deploy keeps the first two in the stack's directory (`/opt/litegen`, or `/opt/<stack>` on a shared host) just before it starts the new version: the dump `backups/litegen-<time>.dump`, and beside it, in `backups/litegen-<time>.files`, the compose files, `.env` and `litegen.env` it replaced. The ten newest are kept, and no deploy removes an image they name. What was written since the dump is lost, but for the copy that step 3 makes.

On the server, for a server with one stack:

1. Pick the deploy to undo, and make sure the server has the image it replaced. Each `.files` folder names the image that one replaced, and the last line here is what runs now (a deploy that stopped before it started anything has no folder):
   ```bash
   cd /opt/litegen
   grep -H '^LITEGEN_IMAGE=' backups/*.files/.env .env
   ```
   As a rule it is the newest. But a deploy that was run again replaced the broken version itself: then take the first of them, whose folder still names the version that worked.
   ```bash
   back=backups/litegen-<time>
   image=$(sed -n 's/^LITEGEN_IMAGE=//p' $back.files/.env | tr -d "'")
   docker image inspect --format '{{.Id}}' "$image" || docker pull "$image"
   ```
   Go on only when it does: without it, the one version left to start is the one you are undoing. A server that builds its own images (`PROXY_BUILD=ondroplet`) can't pull one, since they are in no registry. If this one is gone, have the server build it again, from a checkout on your machine. `<image>` is what `$image` holds, and `<commit>` its last part:
   ```bash
   git archive --format=tar.gz <commit> | ssh root@<server> docker build -t <image> -
   ```
   An image named `<commit>-<hash>` held changes that weren't committed: only the checkout that has them can build it.
2. Stop litegen. The database keeps running:
   ```bash
   dc() { docker compose --env-file .env -f docker-compose.prod.yml "$@"; }
   dc stop litegen
   ```
   On a shared host, `dc` is `docker compose -p <stack> --env-file .env -f docker-compose.prod.yml -f docker-compose.shared.yml`.
3. Keep the database as it is now, as `backups/before-<time>.dump`, then put the deploy's dump in its place:
   ```bash
   sh backup.sh before-$(date -u +%Y%m%dT%H%M%SZ)
   dc exec -T db dropdb -U litegen --force litegen
   dc exec -T db createdb -U litegen litegen
   dc exec -T db pg_restore -U litegen -d litegen --exit-on-error < $back.dump
   ```
4. Put the files back and start the version they name. It answers after a few seconds:
   ```bash
   cp -pR $back.files/. .
   dc up -d
   dc exec -T litegen wget -qO- http://127.0.0.1:4000/health/live
   ```

If the dashboard was deployed with it (`node deploy.js web` or `all`), put that back too: the server keeps no older copy, so on your machine check out `<commit>`, the last part of the image's name, and run `node deploy.js web`.

The next `node deploy.js proxy` replaces the files again, so deploy from a commit that works. What litegen keeps (`litegen_assets`, or your bucket) isn't part of the dump, and rolling back leaves it as it is.

---

## Reservations recorded but not taken (SQLite)

**Signals:** the startup error `the database lacks migration 030's trigger reservations_take`; requests are charged less than they cost, and budgets and quotas don't hold requests in flight.

On SQLite a billed request's reservation is taken by the trigger `reservations_take` as its record is inserted (migration 030). A database restored without the trigger records each reservation without taking it, so each request settles to its cost less its estimate, about nothing. Postgres uses no trigger for this. Re-create it with the `CREATE TRIGGER IF NOT EXISTS reservations_take` statement at the end of `litegen-core/migrations/sqlite/20240101000030_reservations.sql`, run in `sqlite3` against the database file; it takes effect at once, with no restart. Charges already settled without it stay as they were.

---

## Database growing: what grows, and how to bound it

**Signals:** the database file (SQLite) or database (Postgres) keeps growing; `request_logs` or `request_artifacts` holds millions of rows.

What grows with traffic, and what bounds it:

| Table | Holds | Bounded by |
|---|---|---|
| `request_artifacts` | each request's prompt and params, and a link to its output. Up to 2 MiB of an image that no file could be kept of, and of every image that an older version logged ([be rid of those](#pictures-in-the-database)) | `logs.artifact_retention_days`, or else `logs.retention_days`; kept for good unless set |
| `request_logs`, `request_log_tags` | a row per request (model, cost, status, latency, who it's billed to) and its spend tags | `logs.retention_days`; kept for good unless set |
| `request_log_sums` | what the requests of deleted applications and organizations came to: a row for each organization, day, model, provider, medium and status | `logs.retention_days`; kept for good unless set. A few rows for each day |
| `generations` | a row per job: its status, cost, assets and request | Not deleted by any retention. `storage_access.retention_days` deletes the files a job kept, and so does [litegen's own disk after 7 days](storage-access.md#retention-and-deleting) where none is set; the row stays, as the billing record |
| `webhook_outbox`, `webhook_deliveries` | each webhook delivery and attempt | `webhooks.log_retention_days`; kept for good unless set |
| `login_attempts` | a row per password checked: the email, the address, when | itself: each check deletes the rows older than 15 minutes |
| `sessions` | a row per dashboard sign-in: the account, the address, the browser | itself: each sign-in deletes the ones that have run out, six to seven days after their last use |
| `idempotency_keys` | a row per request that came with an `Idempotency-Key`: its answer, for a repeat of it. With Postgres also the id of each request that a deleted application made in its last hour, so that `request_log_sums` counts it once | itself: each goes an hour after its day at the latest |
| `audit_log` | management changes | nothing: prune it by hand ([Audit log full](#audit-log-full)) |

**Bound the request log** in `litegen.yaml`, then restart:

```yaml
logs:
  retention_days: 90            # each log row, with its spend tags; 0 keeps them (the default)
  artifact_retention_days: 14   # each artifact, sooner; 0 follows retention_days
```

The variables are `LITEGEN__LOGS__RETENTION_DAYS` and `LITEGEN__LOGS__ARTIFACT_RETENTION_DAYS`. Each takes 0 to 36500 days. litegen refuses to start when artifact days exceed a nonzero `retention_days`, naming both keys.

- **What happens.** Every replica's retention sweep runs 5 minutes after start, then hourly. Each round deletes, on the database's clock, the artifacts and log rows older than their retention, 1000 of each a batch (100 artifacts while there are [pictures themselves](#pictures-in-the-database) among them). It goes on while batches come back full, for up to 10 minutes. A large backlog, as on the first start with a retention on an old database, is worked off over several rounds. Each round that deleted something logs `retention sweep: deleted the request log past its retention`, with `logs=` and `artifacts=` counts. Two replicas purging at once is harmless.
- **SQLite.** It takes one writer at a time, so whoever writes waits for their turn. This purge and the webhook log's wait 150 ms after each batch, so that requests don't each wait for one.
- **What you lose.** `GET /v1/logs`, `GET /v1/stats`, `GET /v1/spend/report` and `GET /v1/spend/logs` read only the rows kept, and so do the dashboard's Overview, Logs and Spend pages. Export the spend you need before setting a retention shorter than your reporting period. `GET /v1/logs/{id}/artifact` answers 404 once the artifact is gone. Budgets and key quotas keep their own running totals, so they aren't affected, and generations aren't deleted.
- **Disk space.** Deleted rows free pages that new rows reuse, so once the backlog is gone the database levels off at about the size of its kept window, but its size on disk doesn't shrink. On SQLite, `VACUUM` gives the space back. It rewrites the whole file, needs free disk for two more copies of what is left (one of them in `litegen.db-wal`), and holds every write until it finishes, so stop litegen for it, or run it in a quiet hour after the backlog is gone. On Postgres, autovacuum makes the space reusable; `VACUUM FULL request_artifacts` gives it back but locks the table while it runs.

---

## The disk is full

**Not this** when Postgres says `could not resize shared memory segment … No space left on device`, and only reports answer 503: its container has too little shared memory. `docker-compose.yml` gives it 256 MB (`shm_size`); one that you run yourself needs [`--shm-size=256m`](deploying.md#one-container).

**Signals:** the log says `No space left on device`; Postgres stops, or takes nothing new, and what needs it answers 503; a deploy or the nightly backup says `Not enough room for a backup`; finished jobs stay `processing` and are tried again.

1. See what takes the room: `df -h`, then `docker system df`, and on a server deployed with `deploy.js` `du -sh /opt/litegen/*`.
2. Make some at once, the safest first:
   - images and build remains that nothing uses: `docker image prune -a` and `docker builder prune`. The version before the running one goes with them, unless a container uses it: with `deploy.js`, delete the older `backups/*.files` instead, and leave the images to the next deploy.
   - old dumps, once a newer one is somewhere else ([backups](deploying.md#backups)).
3. Start what has stopped: `docker compose up -d`. litegen itself needs no restart: it writes again as soon as there is room, on SQLite too, where everything that changes something answered 503 meanwhile. Jobs whose files couldn't be stored are delivered within seconds; nothing is lost or billed twice. A picture that was made just then was handed over. It is in the log and under Generations within half a minute, with its file if there was room for that.
4. So that it doesn't come back, find what grows:
   - the database, most of all prompts, and the pictures that older versions put there: [bound it](#database-growing-what-grows-and-how-to-bound-it), and [be rid of those](#pictures-in-the-database);
   - kept results. litegen's own disk lets each go after 7 days, unless a retention was set: a longer one, or 0 for good, holds there too. Set a shorter one, or keep them in a bucket ([storage-access.md](storage-access.md#retention-and-deleting));
   - Docker's own logs: the compose files keep 250 MB for each container. A container that you started with `docker run` keeps all of it unless you say otherwise: `--log-opt max-size=50m --log-opt max-file=5`.

---

## Pictures in the database

Older versions put up to 2 MiB of every image into `request_artifacts`, beside the file that litegen keeps: about a gigabyte for 500 images. New requests are logged with a link to the file. The old copies stay until `logs.artifact_retention_days` or the generation's own delete takes them. To put the link in their place now, run this on SQLite or Postgres until it changes no row (`psql` says `UPDATE 0`; in `sqlite3`, ask `SELECT changes();`):

```sql
UPDATE request_artifacts
SET output_kind = 'url', output_truncated = FALSE,
    output_value = (SELECT g.result_url FROM generations g WHERE g.id = request_artifacts.request_id)
WHERE request_id IN (
  SELECT a.request_id FROM request_artifacts a JOIN generations g ON g.id = a.request_id
  WHERE a.output_kind = 'b64' AND g.result_url IS NOT NULL AND g.files_deleted_at IS NULL
  LIMIT 1000);
```

It takes only images whose file is there. The database doesn't shrink by itself: see **Disk space** [above](#database-growing-what-grows-and-how-to-bound-it).

---

## A SQLite database's files

While litegen runs, its SQLite database is three files: `litegen.db`, and `litegen.db-wal` and `litegen.db-shm` beside it. What was written last stands in the `-wal` file, and moves into `litegen.db` a few megabytes at a time. When litegen stops, all of it moves, and one file is left.

- **Copy it** with `scripts/backup-db.sh`, or with `sqlite3 litegen.db ".backup copy.db"`. Both work while litegen runs. A plain copy of `litegen.db` alone is whole only when litegen has stopped and no `litegen.db-wal` is there. If one is (litegen was killed), copy the three files together, or start and stop litegen once.
- **Put a copy back** with litegen stopped: delete `litegen.db-wal` and `litegen.db-shm` first, since they belong to the database that was there, then put the copy in the place of `litegen.db`.
- **Keep it on a disk of the machine.** On a network share (NFS, SMB) the connections can't share the memory that such a log takes. litegen then says at its start `the SQLite database keeps no write-ahead log`, and why, and goes on without: whoever writes waits for whoever reads, so one long report can hold up every request. It says the same when another program is using the database just then. The next start tries again.

---

## Audit log full

**Signals:** DB disk usage growing unboundedly; `audit_log` table row count very high.

The `audit_log` table grows indefinitely — there is no automatic TTL or rotation. Periodically archive or prune old rows.

**Prune entries older than 90 days (SQLite):**
```sql
DELETE FROM audit_log WHERE created_at < date('now', '-90 days');
```

**Prune entries older than 90 days (Postgres):**
```sql
DELETE FROM audit_log WHERE created_at < NOW() - INTERVAL '90 days';
```

Run `VACUUM` (SQLite) or `VACUUM ANALYZE` (Postgres) after bulk deletes to reclaim disk space. Consider scheduling this as a weekly maintenance job.

---

## Provider credentials at rest

**Signals:** A start logs that `encrypt_provider_credentials` is off, or names runtime provider configs that keep credentials in plain text, or that keep encrypted ones while it is off. Or a rollback to a version from before 2026-11-15 is coming.

Runtime provider configs keep their extra header values and the user info of their URLs (`api_base`, URLs in `options`) in plain text in `provider_configs.settings_json` until the gateway setting `encrypt_provider_credentials` is on ([provider-config.md](provider-config.md#credentials-at-rest)). Then they are encrypted with the config's keys, and a version from before 2026-11-15 can't read the rows: it sends `[redacted]` in place of each value. A start never changes the rows. Only a save of the gateway settings does, on the replica that takes it, so replicas on two versions never undo each other.

To turn it on:

1. Set the same `LITEGEN__SECRETS_KEY` on every replica.
2. Upgrade every replica to this version. A single replica can go straight to step 3.
3. Read the settings (`GET /v1/admin/settings`) and save its `settings` back with `"encrypt_provider_credentials": true` (`PUT /v1/admin/settings`). The `PUT` clears the other fields it isn't sent; this one, left out, keeps its stored value. The replica that takes the save encrypts every stored row. Its log line (`runtime provider configs stored again as encrypt_provider_credentials says`) and the `provider.encrypt_credentials` audit entry say how many rows, and which.

A version from before 2026-11-15 won't start on this database at all: it refuses the migrations it doesn't know (see **Migration failures on upgrade**, step 4). So a rollback means restoring the database backup taken before the upgrade, which holds the rows as older versions read them.

Only if you must keep this database and start an older binary on it, by deleting the newer rows from `_sqlx_migrations` (unsupported; the next upgrade can't re-apply those migrations cleanly, so restore the backup before upgrading again):

1. Save the settings with `encrypt_provider_credentials` set to `false` or `null` (a save that leaves it out keeps it on). The replica that takes the save stores every row as older versions read it (a `provider.decrypt_credentials` entry). A 500 means some rows weren't stored again: send the same save again, which changes only what is left.
2. Run the deletes of [step 4 here](upgrading.md#reset-and-invitation-links-across-the-041-upgrade) and of [step 3 here](upgrading.md#sessions-across-the-044-upgrade).
3. Delete the newer migrations' rows from `_sqlx_migrations` and start the older version. Don't turn the setting on again until every replica runs this version.

A row whose keys don't decrypt with the replica's secrets key can't be stored again either way. A warning names it, and no version can use it until its keys are saved again. Database backups taken while the setting was off hold the values in plain text.

---

## Locked-out user can't log in

**Signals:** Someone signing in gets "Too many wrong passwords. Try again later." (429 `locked_out`). `Retry-After` says in how many seconds they can try again.

Five wrong passwords for an email from one address within 15 minutes lock that email out for that address. The person can still sign in from another network, so a stranger guessing elsewhere doesn't keep them out. A hundred wrong ones from all addresses together lock the email out everywhere. A right password starts the count again. The password that accepts an invitation as an existing account, and the current password when changing one's own, count too.

1. Confirm it. `login_attempts` has a row for each password checked in the last 15 minutes, with the address it came from:

```sql
SELECT attempted_at, address, success FROM login_attempts WHERE email = 'joe@example.com' ORDER BY attempted_at;
```

2. Wait until `Retry-After` has passed, or clear the count, which is safe at any time:

```sql
DELETE FROM login_attempts WHERE email = 'joe@example.com';
```

3. Many addresses in that list mean someone is guessing the password. Clearing the count lets them go on too, so block their addresses in front of litegen first.
4. If the person has also forgotten their password, issue a reset link (see **Forgot password emails not sending** below).

**429 `rate_limited`, for many people at once.** Each address may send 30 sign-in requests a minute (`auth.rate_limit_per_minute`): logins, signups, accepted invitations, reset requests and reset confirmations together. An IPv6 address counts by its /64. litegen takes the visitor's address from `X-Forwarded-For` only when the connection comes from this machine or a private network. Behind a proxy with a public address (a CDN, say) every visitor counts as that proxy, so put a proxy of your own in between, raise the limit, or turn it off with 0.

**503 `sign_in_busy`.** litegen checks two to four passwords at once, one per core, since each takes 64 MiB of memory. A password that waits five seconds for its turn is answered 503 with `Retry-After`. A short burst passes by itself. One that goes on means someone is flooding the sign-in routes: lower `auth.rate_limit_per_minute`, or block the addresses that `login_attempts` lists.

---

## OAuth callback failing

**Signals:** GitHub or Google shows `redirect_uri_mismatch` instead of asking the person, or the sign-in page says GitHub or Google could not be reached (`/login?error=oauth_upstream_error`).

1. For `redirect_uri_mismatch`: register `<CALLBACK_BASE>/auth/redirect` with both providers, character for character, where `<CALLBACK_BASE>` is `LITEGEN__OAUTH__CALLBACK_BASE`: scheme, host, the prefix a proxy serves the API under if there is one, and no trailing slash.
2. For `oauth_upstream_error`: the log has a warning with the reason (`a provider people sign in with …`). A client secret that was replaced at the provider shows there as `incorrect_client_credentials` (GitHub) or `invalid_client` (Google). litegen must reach `github.com` and `api.github.com`, or `oauth2.googleapis.com` and `openidconnect.googleapis.com`.
3. `sign_in_expired` means the round trip took over ten minutes, or came back to another browser or another host name than it began on: `CALLBACK_BASE` must be on the host people open the dashboard on.
4. A change to these variables takes a restart.

---

## OAuth "account_not_invited"

**Signals:** Someone signs in with GitHub or Google and the sign-in page says no account has their address (`/login?error=account_not_invited`).

In single-tenant mode a sign-in makes no account on its own: it signs in to an account connected to the provider, or accepts an invitation. An account that isn't connected to the provider yet answers `email_password_account` instead, or `account_exists` when it has no password: its owner signs in the way they did before, then connects the provider under **Account**.

1. An Owner or Admin (or the master key) invites the user: the dashboard (`/users` → Invite), or `POST /v1/orgs/{id}/members`. LiteGen sends no email: the answer carries the invitation's link (`invite_url`, or `/invite/<token>` on the dashboard), which they send to the user. A `users` row inserted by hand doesn't work: a provider never gets in by the address alone.
2. The invite email must exactly match the primary email on their GitHub/Google account.
3. The user opens the link and chooses **Sign in with GitHub** or **Google** there. A lost link can't be shown again: revoke the invitation (`DELETE /v1/orgs/{id}/invitations/{invitation_id}`; `GET /v1/orgs/{id}/invitations` lists them) and invite again.

---

## Proxy refuses to start: "refusing to start … no LITEGEN__MASTER_KEY"

**Signals:** On boot the process prints `FATAL: refusing to start. Single-tenant mode has no LITEGEN__MASTER_KEY set, so every request would have full admin rights without a key, and the public could reach this server: …` and exits with code 1.

**Cause:** In single-tenant mode a request without a key has full admin rights, which is meant for local development only. The startup self-check (`AppConfig::startup_security_check`) refuses that wherever the public could reach the server: on a non-loopback bind, or with a `server.public_base_url` that isn't loopback, since a proxy then hands it public traffic. A blank or whitespace-only `LITEGEN__MASTER_KEY` counts as unset: the config file's `master_key` then stands, if it has one.

**Fix (pick one):**
1. Set a real master key, `LITEGEN__MASTER_KEY=<the output of openssl rand -hex 32>`, and restart (recommended).
2. For use on this machine only: bind `LITEGEN__SERVER__HOST=127.0.0.1` and leave `server.public_base_url` unset. Never behind a reverse proxy, which would hand the public your admin API.
3. Intentionally run with no auth (trusted network / fronting auth proxy) — `LITEGEN__ALLOW_NO_AUTH=true`; the process starts but logs a loud `SECURITY` warning. Set `LITEGEN__SERVER__PUBLIC_BASE_URL` to the address people use too: to a name it doesn't know such a server answers 403 `forbidden_host`.

Hosted mode (`LITEGEN__MODE=hosted`) is never blocked by this check — the bypass is disabled there, so unauthenticated requests get `401`.

---

## Owner accidentally locked out

**Signals:** The Owner cannot log in and there is no other Owner (only one Owner exists at a time); `system:transfer_owner` capability is inaccessible.

The Owner is the only role with the `system:transfer_owner` permission. Recovery steps:

1. Set the master key if not already set: add `LITEGEN__MASTER_KEY=<a-long-random-secret>` to the environment and restart the process.
2. Use the master key via Bearer token to find the accounts, with their user ids and roles in the default org (the Members page's list; `GET /v1/users` lists every account with its own role, and takes the master key too since 2026-11-15):
   ```bash
   curl -H "Authorization: Bearer <master-key>" \
     http://localhost:4000/v1/orgs/00000000-0000-0000-0000-000000000001/members
   ```
3. If the user's password needs resetting, issue a password-reset link (see **Forgot password emails not sending**).
4. To make an account the Owner, transfer ownership to it with the master key. In single-tenant mode the Owner is recorded twice, in the account's role and in the default org's membership (which holds the permissions), and this call moves both in one transaction. The account must be an active member of the default org:
   ```bash
   curl -X POST -H "Authorization: Bearer <master-key>" -H "content-type: application/json" \
     -d '{"new_owner_user_id": "<user id>"}' \
     http://localhost:4000/v1/orgs/00000000-0000-0000-0000-000000000001/transfer-owner
   ```
   Don't set `users.role` by hand: that changes only one of the two records. To clear a lockout from failed logins, `DELETE FROM login_attempts WHERE email='owner@example.com';`.
5. Remove or rotate `LITEGEN__MASTER_KEY` after recovery is complete.

**At startup, the log warns "the deployment's Owner is recorded differently…"** (target `security`). This means the two records disagree. Transfers made before 2026-11-05 moved only one of them, and a hand edit can do the same. The warning lists the accounts each record names; the membership one holds the Owner's permissions. Run step 4 once for the intended Owner, and the next start is quiet.

---

## Forgot password emails not sending

**Signals:** User requests a password reset but receives no email.

LiteGen sends no email. The self-service request (`POST /v1/auth/password-reset/request`) always answers `{"ok": true}`, at the same speed whether or not the email has an account, and stores, logs and delivers nothing (unless `dev.expose_reset_tokens` is on, for local tests). A reset link comes from an admin who outranks the account, or from the master key.

**Recovery flow:**
1. Find the account's id: `GET /v1/users` with the master key (or as the deployment's Owner or an Admin), or the org's Members page.
2. **If the account may be in someone else's hands** (a stolen password or session, a lost laptop), deactivate it first: `PATCH /v1/users/<user id>` `{"is_active": false}`, or `DELETE /v1/users/<user id>`. In one step that:
   - ends its sessions, and revokes its apps' OAuth sign-ins and the codes they haven't redeemed yet;
   - deletes its unused reset links, and the ones it issued;
   - revokes the pending invitations it sent, in every org (each an `invitation.revoke` audit entry with `"reason": "inviter_deactivated"`);
   - moves its sign-in epoch on, so a sign-in still in flight (a login checking the password, an app's approval or code exchange) is refused when it lands, and so is a reset link or an invitation it was sending (`401 sign_in_ended`, nothing stored).

   Every API key the account owns stops at once, since a key whose owner is inactive is refused: that outruns anyone minting new keys from a key or a session. Then, while it is deactivated:
   - **Revoke its API keys** with the master key, each one: `DELETE /v1/keys/<key id>`. The master key may revoke a key in any org, and a revoked key never works again, whoever asks, so make new ones for what still needs one. They would work again once the account is reactivated. Blocking them (`POST /v1/keys/<key id>/block`) isn't enough: an org's Owner lifts any block in it, and in hosted mode every signup is the Owner of its own org, this account perhaps too. A stolen session makes keys in every org the account belongs to, including any it created. The database lists all the account owns, in every org: `SELECT id, org_id, name FROM api_keys WHERE owner_user_id = '<user id>' AND is_active;`.
   - **Check the audit log in each org the account belongs to**, with the master key: `GET /v1/audit?org_id=<org id>`. Without `org_id` it reads one org only (the default org in single-tenant mode; in hosted mode only the entries filed under no org). The orgs: `SELECT org_id FROM organization_members WHERE user_id = '<user id>';`. Look from when the account may have been taken until a moment after the deactivation: a write in flight when the deactivation committed can land just after it. Look for:
     - members it added, invited or changed (`org.member.*`, `invitation.create`, `user.update`);
     - keys it made (`key.create`);
     - links it issued (`user.password_reset_link`);
     - changes to the gateway: provider settings and credentials (`provider.configure`, `provider.reset`, `org.provider_credential.upsert`), gateway settings (`settings.update`) and app access (`app.access.update`). A provider's `api_base` can be pointed at any address, which is then sent that provider's key with every request: set it back, and rotate that vendor key with the vendor.

     Remove or revoke what you don't recognize.

   In hosted mode the master key may deactivate any account, a tenant's signup (an org Owner) included: ownership is each org's, not the account's. The single-tenant deployment's Owner can't be deactivated; for that account see **A compromised Owner** below.
3. Issue a link: `POST /v1/users/<user id>/password-reset`.
   - The master key may for any account, and is the only way for the deployment's Owner.
   - A person may only for an account they outrank in every org it belongs to, as an Owner or Admin there (an Admin for Members and Viewers, an Owner for Admins too), and never for their own account: they change their password with `PATCH /v1/account`.
   - For a deactivated account, only someone who may reactivate it: in single-tenant mode a person who outranks it in the deployment's org, and in either mode the master key. A link from before the deactivation is gone, so the link must be issued after it.
   ```bash
   curl -X POST -H "Authorization: Bearer <master-key>" \
     http://localhost:4000/v1/users/<user id>/password-reset
   ```
4. The answer carries the `token` and, when `server.public_base_url` is set, `reset_url` (the dashboard's `/reset-password/<token>` page). It is shown only once. Send it to the person out of band (Slack, your own email).
5. They set a new password at that page, or with `POST /v1/auth/password-reset/confirm` `{"token": "...", "new_password": "..."}`. The token works once, for 1 hour. For an expired one, issue another: a new link voids the account's older unused ones.
6. Setting the password reactivates a deactivated account, and ends every sign-in again in the same step: its sessions, its apps' OAuth sign-ins and their unredeemed codes, with the sign-in epoch moved on. Its API keys work again, so whenever someone else may have held the account, revoke them while it is still deactivated (step 2): a stolen session makes keys as easily as a stolen password. A GitHub or Google account connected to it still signs in too. If that one may be in someone else's hands as well, have the person take it off as soon as they are back in (**Account**, or `DELETE /v1/account/connections/{provider}`), which ends the sign-ins it made.
7. Confirming also checks, in the same step, that whoever issued the link may still issue it: still active, still above the account in every org it belongs to, and, for a deactivated account, still allowed to reactivate it. Otherwise it answers `400 invalid_token` ("The link's issuer may no longer issue it") and changes nothing: issue a new link. The master key's links always qualify. An issuer's unused links are also deleted as soon as the issuer is deactivated, removed from an org, or has a role changed.

**A compromised Owner (single-tenant).** The deployment's Owner can't be deactivated, so move ownership out of the way first, then deactivate the old Owner. Do this whether password sign-in is on or off. A reset of the Owner's password alone isn't enough: it leaves the account's API keys working, and an admin-scope key can make new admin-scope keys faster than they can be revoked one at a time. All the calls below use the master key.
1. **Pick who holds ownership meanwhile**: another active member of the default org (`GET /v1/orgs/00000000-0000-0000-0000-000000000001/members`). If the Owner is the only account, make a temporary one:
   1. Invite it: `POST /v1/users` `{"email": "<an address you control>", "role": "admin"}`.
   2. Accept it with the answer's `token`: `POST /v1/auth/invitations/<token>/accept` `{"password": "<long random>"}`. This works with password sign-in off too. The account only receives ownership and never needs to sign in.
2. **Transfer ownership to them.** Each route takes its own body:
   ```bash
   curl -X POST -H "Authorization: Bearer <master-key>" -H "content-type: application/json" \
     -d '{"new_owner_user_id": "<their user id>"}' \
     http://localhost:4000/v1/orgs/00000000-0000-0000-0000-000000000001/transfer-owner
   # or
   curl -X POST -H "Authorization: Bearer <master-key>" -H "content-type: application/json" \
     -d '{"new_owner_id": "<their user id>"}' \
     http://localhost:4000/v1/users/transfer-owner
   ```
   The old Owner is now an Admin.
3. **Deactivate the old Owner**: `DELETE /v1/users/<old owner id>`. In one step that ends its sessions, OAuth sign-ins and unredeemed codes, deletes its unused reset links and the ones it issued, and revokes the pending invitations it sent. It also moves its sign-in epoch on, so a sign-in, a link or an invitation still in flight is refused. Every API key the account owns stops at once (a key whose owner is inactive is refused), which outruns a thief minting new keys from a key or a session.
4. **Revoke its API keys while it is deactivated**, with the master key, in every org: `DELETE /v1/keys/<key id>` for each key the step-2 SQL of the recovery flow above lists. They would work again once it is reactivated.
5. **Check the audit log in each org the account belongs to** (`GET /v1/audit?org_id=<org id>` with the master key), for the entries step 2 of the recovery flow above lists, gateway changes included, from when the account may have been taken until a moment after the deactivation. Remove or revoke what you don't recognize.
6. **Reactivate the account** once the person has their sign-in back. Reactivating moves its sign-in epoch on, so nothing made while it was deactivated comes back.
   - With password sign-in on, issue it a link while it is still deactivated: `POST /v1/users/<old owner id>/password-reset`. Hand the link over. Their confirm sets the new password and reactivates the account in one step. Don't reactivate it first with `PATCH`: the old password would work again until they set a new one.
   - With password sign-in off (`auth.allow_password: false`, which refuses a confirm with `password_auth_disabled`), reactivate it with `PATCH /v1/users/<old owner id>` `{"is_active": true}`. They sign in with GitHub or Google, once they hold those accounts again.
7. **Transfer ownership back** to them once the account is active again, with the call from step 2 and their id.
8. **Restore the temporary Owner's role.** Transferring ownership leaves the account that held it an Admin. Set its earlier role explicitly: `PATCH /v1/users/<their user id>` `{"role": "member"}` (or `"viewer"`; nothing to do if it was an Admin). If you made a temporary account in step 1, deactivate it instead: `DELETE /v1/users/<its id>`.

Each link issued (`user.password_reset_link`) and each password it set (`user.password_reset`, with `"reactivated": true` when it brought the account back) is in the audit log, under each organization the account belongs to. Changing the account's roles, ownership or memberships deletes its unused links (migration 042's triggers), since the link was checked against the roles at the time, and so does deactivating it, also when it was already deactivated: issue a new one after such a change. A person who changes their own password (`PATCH /v1/account`) ends their other sign-ins the same way, and deletes the links they issued and any made for them, keeping the session they changed it from. The invitations they sent stay pending, so a routine password change doesn't void real ones: someone who changes their password because a session was stolen should review them on the Members page (or `GET /v1/orgs/{id}/invitations`) and revoke any they didn't send (`DELETE /v1/orgs/{id}/invitations/{invitation_id}`). The change writes only while nothing moved since it checked the current password: a reset, a deactivation or another change that committed meanwhile makes it answer `401 sign_in_ended`, with nothing written, so a thief looping password changes can't overwrite a reset. LiteGen keeps only a hash of each token, so a lost link can't be shown again: issue another.

**For development:** `dev.expose_reset_tokens: true` (or `LITEGEN__DEV__EXPOSE_RESET_TOKENS=true`) makes the self-service request answer with the token as `_dev_token`. That hands any account to whoever knows its email, so it is for local tests only: see **Refuses to start: a dev token flag**.

---

## Refuses to start: a dev token flag

**Signals:** On boot the process prints `FATAL: refusing to start. dev.expose_reset_tokens (LITEGEN__DEV__EXPOSE_RESET_TOKENS) … the public could reach this server: …` (or the same for `dev.expose_invite_tokens`) and exits with code 1.

**Cause:** The dev token flags are for local tests only. `dev.expose_reset_tokens` answers an unauthenticated reset request with the reset token, so anyone who knows an account's email could take it over. LiteGen refuses to start with either flag on in hosted mode, on a bind other than loopback, or with a `server.public_base_url` whose host isn't loopback (a proxy on the same host forwards public traffic to 127.0.0.1). On a loopback-only single-tenant server it starts, and logs a `SECURITY` warning naming the flag.

**Fix:** Turn the flag off. To hand someone a reset link, issue one with `POST /v1/users/<user id>/password-reset` (see **Forgot password emails not sending**). An invitation's answer carries its token without any flag.

---

## Refuses to start: a bucket without a key

**Signals:** On boot the process prints `FATAL: refusing to start. Files are to go to the bucket … (image_storage.backend is s3), and there is no key for it.` and exits with code 1.

**Cause:** Files are to be kept in a bucket, and there is no key for it: none is set, or a blank one, and LiteGen finds none where it looks by itself (`AWS_ACCESS_KEY_ID` and `AWS_SECRET_ACCESS_KEY`, the default profile of `~/.aws/credentials`, a web identity, the role of the container or the instance). A role that was set up to give one and didn't is named in the message, with why; one that can't be asked yet, since the container is up before its network, say, is asked again for about 8 seconds first. Earlier versions started all the same and kept the files on the server's own disk, where no other server sees them. Only a line of the log said so.

**Fix (pick one):**
1. Set `LITEGEN_S3_ACCESS_KEY_ID` and `LITEGEN_S3_SECRET_ACCESS_KEY`, and start again.
2. On AWS, give the instance, the container or the service account a role that may use the bucket. Where an EC2 instance requires IMDSv2, a container on it reaches the instance's role with a hop limit of 2: `aws ec2 modify-instance-metadata-options --instance-id <id> --http-endpoint enabled --http-put-response-hop-limit 2`.
3. To keep the files on the server's own disk after all: `LITEGEN__IMAGE_STORAGE__BACKEND=local`. **That disk deletes each file after 7 days, those that are there already too,** unless a time is set: with `LITEGEN__STORAGE_ACCESS__RETENTION_DAYS=0` they stay until somebody deletes them.

If this server ran without a key before, what it made is still on its disk, in `LITEGEN_ASSET_DIR` (`data/assets` unless set): [copy it into the bucket](storage-access.md#when-an-address-changes) for its links to work.

---

## Proxy refuses to start: the settings saved through its admin API

**Signals:** On boot the process prints `FATAL: refusing to start. litegen could not load the settings saved through its admin API: …` and exits with code 1.

**Cause:** The gateway settings and model routes saved through the dashboard or `/v1/admin/*` win over the config file. LiteGen can't read them, and won't run on the file's instead: `storage_access` may say `public` there. The message says which:
- a row of `gateway_settings` holds something this version can't read, most often a choice a newer version stored, after a rollback or during an upgrade;
- the database answered with errors for about 8 seconds.

A replica that is already running keeps what it has, logs `could not refresh the runtime configuration` with the same reason, and takes every other change.

**Fix:** Finish the upgrade, or go back to the version that wrote the row. To give the saved settings up and use the config file's: `DELETE FROM gateway_settings WHERE key = 'gateway'` (the settings) or `'model_routes'` (the routes).

**A single provider's config** that can't be read or decrypted doesn't stop a start: that provider is out of service, and an error names it. Give the replica the `LITEGEN__SECRETS_KEY` the config was saved with, or delete the config (`DELETE /v1/admin/providers/{name}`) and set the provider up again.

---

## Startup warning: whoever signs up first becomes the Owner

**Signals:** On boot the log warns `SECURITY: no account exists yet and LITEGEN__OWNER_EMAIL is not set, so whoever signs up first becomes the Owner, and the public could reach this server: …`.

**Cause:** A single-tenant deployment with no account lets its first signup claim the Owner. The warning appears when the server binds an address other than loopback, or has a `server.public_base_url` that isn't loopback.

**Fix:** Set `LITEGEN__OWNER_EMAIL` (or `owner_email` in the config file) to the Owner's address before you expose a fresh deployment, and restart. Then only that address can sign up first. Or sign up yourself before anyone else can reach it. Once an account exists, the warning stops.

---

## Weekly: provider model drift

**Signals:** A vendor shipped a model we don't offer, retired or renamed one we do, or changed a request parameter (sizes, durations, ratios) so our `models/*.yaml` typings no longer match. None of this raises an error until a user hits it.

Run the drift check once a week. See `scripts/model-drift/README.md` for details.

1. In Claude Code, run `/model-drift`. It runs the check, investigates and repairs any broken source (a vendor moved or restructured its docs), then brings back the new, missing and changed items for a decision. Without Claude, run `node scripts/model-drift/check.mjs`.
2. **Exit 2:** a source or definition is broken. The provider's definition in `scripts/model-drift/providers/` needs updating before its results mean anything.
3. **Exit 1:** there is drift.
   - **New:** add the model to `models/<provider>.yaml` with typings verified against the vendor docs, or acknowledge it in the definition with the reason we skip it.
   - **Missing:** confirm against the vendor changelog, then remove or replace the model.
   - **Changed:** `git diff scripts/model-drift/snapshots/` and align the yaml typings.
4. Commit the refreshed snapshots, since they are the baseline for next week's diff.

---

## The server is lost

**Signals:** The machine or its disk is gone. What you need is [a backup](deploying.md#backups) of the database that is somewhere else, a copy of `.env` (or of the deploy's settings file), and, if they aren't in a bucket, of the kept files.

1. Get a new server with Docker, and the version that ran before: the backup may be older than the newest version, never newer.
2. **With compose:** clone the repository, put `.env` back, and go through [the way back](deploying.md#with-compose): database, files, start.
3. **With `deploy.js`:** blank `DO_DROPLET_IP` and `DO_SSH_HOST_KEY` in the settings file, `node deploy.js provision`, then `node deploy.js proxy`, which makes an empty database. Copy the dump into `/opt/litegen/backups/`. On the server, `cd /opt/litegen`, set `back=backups/<its name without .dump>`, and put it in its place by steps 2 and 3 of [Rolling a deploy back](#rolling-a-deploy-back). Then `dc up -d`, and from your machine `node deploy.js web`.
4. Point the domain's DNS record at the new server.
5. What was made since the backup is missing: tell the people whose work that was. Jobs that a vendor was still running then are asked about again, and finish.

---

## LITEGEN__SECRETS_KEY is lost

**Signals:** At its start litegen logs `this provider's stored config can't be applied, so the provider is out of service`, and `vendor keys that 3 organizations stored (for fal and openai) can't be opened`. Generations on such a key answer 500 `the key stored for this provider can't be opened any more`: the key in the settings isn't the one these were saved with, or there is none. A blank line in `.env` is enough for that, or one replica of several without the key.

Look for the old one first: in a copy of `.env`, in the settings of the server before, in a password manager. With it back and litegen restarted, everything is as it was. **It can't be worked out from the database or a backup.** Without it, whatever it encrypted has to be entered again. Accounts, API keys, budgets, logs and results aren't among that, and go on.

1. Set a new one (`openssl rand -base64 32`), copy it somewhere safe, and restart.
2. The gateway's vendor keys: `DELETE /v1/admin/providers/{name}` for each that the log names, then save the key again. (Those from `.env` or the config file were never encrypted, and work.)
3. The organizations' own: each stores its vendor keys again under Providers. Until then their requests to those vendors fail, and don't fall back to yours. To let one use yours meanwhile, delete its key: `DELETE /v1/orgs/{id}/provider-credentials/{provider}`. Which ones: `SELECT org_id, provider FROM org_provider_credentials;`
4. Applications with a bucket of their own store its key pair again (Organization → Storage). Until then new files go to the gateway's store, unless the application says never to.
5. One that reaches its bucket through a role in AWS: its external id follows this key, so it has changed. `GET /v1/apps/{app_id}/storage` shows the new one, for the role's trust policy.
6. Links to files that litegen signed itself stop working. Reading a generation again gives a new one.

---

## Changing the master key

When somebody who knew it has left, or it may have been seen. Nothing else hangs on it: people, their API keys, budgets and logs stay as they are.

1. Put a new one (`openssl rand -hex 32`) in the place of `LITEGEN__MASTER_KEY`, and restart: `docker compose up -d`, or `node deploy.js proxy`. With several replicas, all of them.
2. The old one stops working at that moment. Give the new one to what uses it: scripts, an agent on `/admin/mcp`, whoever signs in with it. Prometheus is better off with [a token of its own](monitoring.md#who-may-read-them).
3. If the old one was in the wrong hands, look at what was done with it: `GET /v1/audit?actor=master-key` (in hosted mode this shows what belongs to no organization; `?org_id=` shows one organization's). An API key made with it goes on working: revoke those you didn't make.

---

# Notes for single upgrades

They are on [upgrading.md](upgrading.md) now.

## Operator entries in the default org's audit log

[upgrading.md, the same heading](upgrading.md#operator-entries-in-the-default-orgs-audit-log).

## Provider header tokens in old audit entries

[upgrading.md, the same heading](upgrading.md#provider-header-tokens-in-old-audit-entries).

## Jobs in flight across an upgrade

[upgrading.md, the same heading](upgrading.md#jobs-in-flight-across-an-upgrade).

## Reset and invitation links across the 041 upgrade

[upgrading.md, the same heading](upgrading.md#reset-and-invitation-links-across-the-041-upgrade).

## Sessions across the 044 upgrade

[upgrading.md, the same heading](upgrading.md#sessions-across-the-044-upgrade).
