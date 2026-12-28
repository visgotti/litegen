# Management API

LiteGen's management API covers what the LiteLLM proxy's management endpoints
do, mapped onto LiteGen's own model: orgs ≈ LiteLLM organizations, apps ≈ teams,
API keys ≈ virtual keys, and end users ≈ customers. Every endpoint is in
`/openapi.json` and in the TypeScript SDK, and most are in Python's too
(`sdks/contract-allowlist.json` lists the rest). Nearly all are also MCP tools
at `/admin/mcp`, LiteLLM's path for its admin MCP; see
[docs/mcp](mcp/README.md).

## Key scopes

An API key holds one or more of three scopes. They split the AI API from the
management API the way LiteLLM's key types do.

| Scope | Opens |
|---|---|
| `generate` | Generating images, video and 3D; cost quotes; job status; mesh conversion; the model catalog (`/v1/models`, `/v1/providers`, `/v1/utils/models3d/formats`) and the generations of the key's app, prompts included (`/v1/generations…`, [whose](#whose-requests-a-key-reads)); cancelling, deleting and revoking the links of the generations its app's owner scope lets it change (by default, its own) |
| `read` | Reads only: the model catalog and generations too, plus request logs, stats, spend, limits and end users; in single-tenant mode, in the deployment's org, also provider health (`GET /health`, which checks the gateway's own vendor keys; in hosted mode only the master key reads it) |
| `admin` | Managing keys, budgets and limits, end users, the audit log and the cache; reading the request logs, stats, spend and limits; in single-tenant mode also the gateway's models, providers, routes and settings, and what it lets each organization use |

No scope opens an organization's people, applications and vendor keys, nor the
accounts: `/v1/orgs…`, `/v1/apps…` and `/v1/users…` take the sign-in of a person or
the master key, and answer a key `403 session_required`. Only their `/limits` are a
key's to manage.

The dashboard's API keys page offers them as presets:

| Preset | Scopes | LiteLLM key type |
|---|---|---|
| AI | `generate` | `llm_api` |
| Management | `read,admin` | `management` |
| AI + management | `generate,read,admin` | `default` |
| Read-only | `read` | `read_only` |

`GET /v1/auth/key` tells a key who it is: its name, the scopes it holds, the
organization and the application it acts in, what it may do there (`permissions`,
in the words `GET /v1/auth/me` has for a person), and whether it runs the gateway
(`operator`). Any key may ask, the master key too, about itself.

`scopes` is a list, `["generate", "read"]`, or the same as text,
`"generate,read"`, which is how every answer has it. A key created without
`scopes` gets `generate,read`. A key never gets a scope
its creator could not grant: only owners and admins, the master key, or an
`admin`-scope key may grant `admin`. That check runs when a key is created and when its scopes
are edited. An unknown scope is a 400.

A key can have its [limits](#limits-and-budgets) from the start: `limits` in
`POST /v1/keys` is what `PUT /v1/keys/{id}/limits` takes, and every answer that shows a key has them, with what it has spent. Both are written
together or not at all, so there is never a key without them:

```sh
curl http://localhost:4000/v1/keys \
  -H "Authorization: Bearer $LITEGEN_MASTER_KEY" -H "Content-Type: application/json" \
  -d '{"name": "website", "scopes": ["generate"], "limits": {"max_budget_usd": 50, "budget_duration": "1mo"}}'
```

### Whose requests a key reads

- **Those of its application.** Its lists have no other's, and by an id it finds none: a
  generation of another application is a 404. An application whose [owner
  scope](storage-access.md#who-may-open-a-file-the-owner-scope) is `org` lets the keys of the whole organization read
  its generations by their ids.
- **As far as the person it acts for may.** A key of an Owner or an Admin reads everybody's, and so does one of the
  organization's own (made with the master key). A Member's or a Viewer's key reads what that person made, signed in or
  with any key of theirs: in the lists, by an id, and as the input of a new job. So a program that shows all of an
  application's generations needs a key of an Owner's or an Admin's.

`GET /v1/auth/key` says which it is: `generation:read:any`, or `generation:read:own` alone. What was spent is for
everybody: the [spend reports and the spend log](#spend) have every request of the key's application.

### A key is an id and a secret

- **The public id**, `pk_live_…`, is safe to show. The dashboard's list and the
  audit log name a key by it.
- **The secret**, `sk_live_…`, is shown once, when the key is made. Programs send it as
  `Authorization: Bearer sk_live_…`, and LiteGen knows by it which organization and
  application they act for.

Rotating a key (`POST /v1/keys/{id}/rotate`) gives it a new pair in place: its name,
scopes, quota and limits stay, and the old secret stops working at once.

A key acts for one person: whoever made it, or rotated it last. It stops when they leave
the organization, and has `admin` only while their role could give it
([when somebody leaves](RUNBOOK.md#a-key-stopped-working-after-someone-left)). Keys made
with the master key belong to the deployment, and one that it rotates keeps its owner.

## Finding a key

`GET /v1/keys` lists the application's keys, a Member's own only. Each says whose
it is (`owner`, a person's id and e-mail address, or `null` for one that belongs to
its organization) and when a generation was last asked for with it
(`last_used_at`, as far back as the [request log](#spend) goes). A key that only
reads leaves no trace there.

`q` finds keys by their name, by their public id (`pk_live_…`) or by what is shown
of their secret (`sk_live_7c8c81d7`, which is what to look for when one turns up
where it shouldn't), in any case. `status` narrows the list to keys that work
(`active`), or to those that are `blocked`, `expired` or `revoked`.

## Key webhooks

A key's `webhook_url` gets a signed `POST` when one of its jobs ends: a video,
a 3D model, or an image delivered later ([async-images.md](async-images.md)).
The body is the generation as `GET /v1/generations/{id}` answers it, with its
`status` (`completed`, `failed` or `cancelled`), its files' links, and the
`metadata` you sent with the request under `metadata.request.metadata`.
`X-Litegen-Delivery-Id` names the delivery, the same on every retry, and
`X-Litegen-Signature` signs the body. `PATCH /v1/keys/{id}` with `"webhook_url": null` (or `""`) removes it;
the key then shows `webhook_url: null`. It is a whole `http` or `https` address;
anything else is refused (400 `invalid_webhook_url`), and so is an `expires_at`
that has passed (400 `invalid_expires_at`). Where it may point:

- **Hosted mode:** public addresses only, for every key.
- **Single-tenant mode:** the deployment's own network (private, loopback and
  link-local addresses) is open only to the deployment's own keys: keys made
  with the master key (no owner), and keys whose owner is an active Owner or
  Admin of the deployment's org. Any other key, a Member's for instance, or
  a key of a side org whose owner is not an Owner or Admin of the deployment's
  org, is held to public addresses. The rule follows the key's owner, whoever
  edits the key, and is checked when the URL is saved (400
  `invalid_webhook_url`), at `POST /v1/keys/{id}/test-webhook`, and at every
  delivery: a demoted or departed Admin's key stops reaching inside at once.
  Set `webhooks.internal_targets: everyone` (`LITEGEN__WEBHOOKS__INTERNAL_TARGETS=everyone`)
  to let any key's webhook reach inside, as before.
- **At startup**, a single-tenant deployment names in its log each active key
  whose stored webhook now gets no deliveries: a `SECURITY` warning per key,
  with the key's id and prefix, its owner and the URL's host (never the rest
  of the URL), then one that counts them (`refused_keys`). It uses the check
  every delivery makes, so nothing is logged with `internal_targets:
  everyone` or when no key is affected. The check runs in the background and
  waits at most 5 seconds for each host's name, so startup never waits for
  it, and a host whose name doesn't resolve then isn't named.

A delivery keeps the first 16 KiB of the endpoint's reply
(`GET /v1/keys/{id}/webhook-deliveries`; one attempt by its `id` there, with all
of what was sent, `GET /v1/keys/{id}/webhook-deliveries/{attempt_id}`).

**Retries.** A delivery is done at the first 2xx answer. A `410 Gone` ends it
at once: the endpoint says it is gone for good. Anything else is retried: a
network error, no answer within 30 seconds, or any other status, a 404 too.
litegen waits 10 seconds, 30 seconds, then 1, 2, 5, 10 and 30 minutes, then 1,
2, 4, 8 and 8 hours between attempts. That makes 13 attempts, the last about
24 hours after the first. After that the delivery is failed, and nothing sends
it again. Each attempt is a row of `GET /v1/keys/{id}/webhook-deliveries`, and
its `delivery_id` names its delivery. A delivery that can't be sent shows there
too, as a row with no `status_code` and the reason in `error_message`: the
key's `webhook_url` was cleared, or it points where the key may no longer
send. Fix that, then send it again by its `delivery_id` (below).

**Each attempt is built when it is sent**, from the generation and its key as
they are then. Its file links are signed then (in a `signed` app they work for
the app's `signed_url_ttl_seconds` from that attempt), it goes to the key's
`webhook_url` of that moment, and the rules above are checked again. A key
whose `webhook_url` was cleared gets no more attempts. The delivery keeps the
payload of its latest attempt once, and the list shows it on each of its
attempts. The first attempt goes once the job is settled, so a cancelled
job's webhook shows its refund (`cost_usd: 0`).

**Sending one again.** `POST /v1/keys/{id}/webhook-deliveries/{delivery_id}/redeliver`
makes a delivery that has ended, `delivered` or `failed`, due again: a fresh
series of attempts under the same delivery id, numbered from 1 again in the
list, with the whole retry schedule. A receiver that still holds that id
from handling it treats it as a repeat. It answers `202` with the delivery's
state (`WebhookDeliveryState`), and a litegen process sends the first attempt
within about a second, to the key's `webhook_url` of that moment and under
the rules above, checked again then. It is refused with `409
delivery_pending` while the delivery is still being sent, with `429
redeliver_too_soon` (and `Retry-After`) within a minute of its last
redeliver, and with `400` when the key has no `webhook_url` or one it may no
longer use. Who may: an `admin`-scope key or the master key, in the key's
org; an Owner or Admin for any key of the org; a Member for a key they own
(`key:test_webhook:own`). A Viewer may list their key's deliveries but not
send one again.

**Keeping the log.** litegen keeps the webhook log until you set a number:
`webhooks.log_retention_days` (`LITEGEN__WEBHOOKS__LOG_RETENTION_DAYS`, 0 to
36500) is 0 unless set, which keeps every delivery and attempt row for good.
Once it is set, the hourly retention sweep deletes a delivery that ended, and
each attempt row, that many days after it ended or was made, on the
database's clock. A delivery still being sent is never deleted.

**Duplicates.** Every request carries `X-Litegen-Delivery-Id`: `whd-` and a
UUID. It is the same on every attempt of one delivery, and new for the next
delivery. Delivery is at least once: an endpoint can get one delivery twice,
for instance when its 2xx is lost or comes after 30 seconds, or when the
litegen process sending it stops mid-attempt and another sends it again. So
keep the ids it has handled for a day, and answer a repeat with a 2xx without
acting on it again. The signature covers the body, not this header. Each
`POST /v1/keys/{id}/test-webhook` sends one attempt with an id of its own,
signed like a job's webhook.

**What a restart loses.** Nothing. The job's terminal write saves its webhook
as a delivery in the database, in the same statement, and every litegen
process sends the deliveries that are due. The process that ended the job
sends the first attempt; should it die first, another sends it 30 seconds
after the job ended. A crash, a kill or a restart only delays them: another
process, or the same one once it is back, takes a dead one's deliveries over
within a minute, and one waiting for its next attempt keeps its time. A
graceful stop lets the attempts in flight finish within its grace
(`server.shutdown_grace_secs`) and leaves the rest due; an attempt still
sending when the grace ends is sent again by another process once its claim
lapses (60 seconds), never while it may still be under way. The job's outcome is
also at `GET /v1/generations/{id}` (or `GET /v1/videos/{id}`,
`GET /v1/models3d/{id}`).

### Checking that a webhook came from litegen

Anyone who learns a `webhook_url` can post to it, so check the signature before
you trust a webhook. Its `X-Litegen-Signature` header is `sha256=` and a hex
HMAC-SHA256 of the raw body. The HMAC's key is the SHA-256 of the API key, in
hex, not the API key itself:

```sh
SECRET=$(printf %s "$LITEGEN_API_KEY" | openssl dgst -sha256 -r | cut -d' ' -f1)
openssl dgst -sha256 -hmac "$SECRET" -r < body.json    # equals what follows "sha256="
```

Both SDKs do it for you, and compare in constant time: `verifyWebhook(body,
signature, apiKey)` in TypeScript and `verify_webhook(body, signature, api_key)`
in Python.

- **Use the body as it arrived**, before anything parses it. JSON written
  again is other bytes, and its signature is another one.
- **After a key is rotated**, its webhooks are signed with the new secret,
  retries of older deliveries included.
- **Drop repeats** by `X-Litegen-Delivery-Id`: every attempt of one delivery
  carries the same id.

## Limits and budgets

Each principal can have one **limits** row: a key, an org, an app, an org
member, or an end user. The gateway's operator can set a second one for an org,
which its Owner can't change
([below](#what-the-operator-lets-an-organization-use)).

| Field | Meaning |
|---|---|
| `max_budget_usd` | Hard cap for the current window. A request that would exceed it gets **402 `budget_exceeded`**: what requests under way may come to counts too, so that they can't pass it together. Once so much is really spent that a request finds no room, a `budget.hard_limit_reached` audit entry is written and an [alert](#alerts) sent, once per window. |
| `soft_budget_usd` | Alert threshold. Once so much is spent, a `budget.soft_limit_reached` audit entry is written and an [alert](#alerts) sent, once per window. |
| `budget_duration` | Window length: `30s`, `30m`, `12h`, `30d`, `1w`, `1mo`. Leave it out for a lifetime cap. Windows roll forward from when the budget was set: those of months end on that day of the month, or on the last day of a shorter one. Changing it starts a fresh window, with nothing spent; any other edit leaves the spend as it is. |
| `allowed_models` | Model allowlist. Any other model gets **403 `model_not_allowed`**. |
| `rpm_limit` | Generations per minute. Over it: **429** with `Retry-After`. (An API key's own `rpm_limit`, set on the key itself, [counts more](#a-keys-rpm_limit).) |
| `max_parallel_requests` | Cap on requests in flight. Over it: **429 `parallel_limit_exceeded`**. |
| `metadata` | Free-form JSON object. |

Whoever runs the gateway is told of a budget that is reached ([Alerts](#alerts)).

A generation is checked against every row that applies to it: its key, its
org, what the operator lets that org use, its app, the member who owns the key
or session, and the end user. The strictest limit wins. What needs no price is checked first, before anything the
request names (a reference, a clip, a mesh) is read: the model, a blocked end
user, a budget already spent, the rpm and parallel limits. Then the price is
reserved on every row before dispatch (on a [model
route](gateway-settings.md#model-routes), the most any of its deployments may
cost), and each row is settled to the actual cost after it. If any row refuses, the reservations already taken are rolled
back. The key's older `token_quota` (a cap in USD for its whole life, not for a month) still applies as well:
a key that spent it gets **402 `quota_exceeded`** for a new generation, and
still reads, polls and cancels what it made. A row's `spend_usd` includes what
requests in flight hold. A request whose replica crashed holds its
reservations for about two minutes more, until any replica's sweep gives them
back ([scaling.md](scaling.md#several-replicas), "Reservations"). Spend is
counted in the window in which the request was reserved. A refund or give-back
that arrives after the window rolled comes off the new window's spend, never
below zero. An example is a video job charged just before the roll that fails
just after it. The new window can therefore undercount by at most the prices
of the requests in flight at the roll.

The org's allowed-model pool and the app's model access
(`/v1/orgs/{id}/allowed-models`, `/v1/apps/{id}/allowed-models`) hold for a
generation, and so does the `allowed_models` of every row above: any other model
is a 403 `model_not_allowed`. A quote (`POST /v1/images/cost`, `/v1/videos/cost`,
`/v1/models3d/cost`) refuses the same models. It asks for no budget and no
quota: what something costs can be asked without the money for it.

`GET /v1/models` lists only the models the caller may use;
`GET /v1/models?all=true` lists every model the gateway serves (the dashboard's
Providers page edits the pool from it, so a model left out of the pool stays
listed to be added back). An org's pool has a `mode`: `all`, or
`select` with the models it allows, where an empty list allows none.

| Endpoint | |
|---|---|
| `GET /v1/limits?entity_type=` | The limits rows in the caller's org, newest first, a page at a time, each with the name of whom it holds (`entity_name`) |
| `GET /v1/limits/me` | Everything that limits the caller (LiteLLM `/key/info`): the rows that apply to it, its key's own quota, spend and requests a minute (`key`), and whether its organization or application allows some models only (`models_restricted_by`) |
| `GET/PUT/DELETE /v1/keys/{id}/limits`, `POST …/reset` | Key limits; `reset` zeroes the window's spend |
| `POST /v1/keys/{id}/block`, `/unblock` | Block or unblock a key ([below](#blocking-and-revoking-a-key)) |
| `GET/PUT/DELETE /v1/orgs/{id}/limits`, `POST …/reset` | Org budget |
| `GET/PUT/DELETE /v1/apps/{app_id}/limits`, `POST …/reset` | App (team) budget |
| `GET/PUT/DELETE /v1/orgs/{id}/members/{user_id}/limits`, `POST …/reset` | Member budget: covers the member's session requests and every key they own |
| `GET/PUT/DELETE /v1/admin/orgs/{id}/limits`, `POST …/reset` | What the operator lets an org use (gateway admin only) |
| `GET /v1/admin/orgs/limits?q=` | Every organization, newest first, with what the operator lets it use and whether it is suspended, a page at a time (gateway admin only). `q` finds one by its name or by the beginning of its id, in any case |
| `POST /v1/admin/orgs/{id}/suspend`, `…/resume` | [Stop an organization](#suspending-an-organization), and let it go on (gateway admin only) |

A `PUT` clears every field left out, but for the few whose loss would open a
door (`PUT /v1/admin/settings` names them), so a field the request doesn't have is
refused, here and on the end-user and gateway endpoints below: 400
`unknown_field`, with its path in `param`. LiteLLM's `max_budget`, say, would
otherwise take the budget off.

What a `GET` answered can be changed and sent back whole. A request sets only
the fields it takes, so a change anywhere else in the answer is refused and not
lost in silence: another budget in a key's `limits`, say, which
`PUT /v1/keys/{id}/limits` sets, or another `slug` for an organization. That is
a 400 `unknown_field` too, with the field in `param`, and the message names the
route that sets it, if there is one. Passed over, whatever they say, are sums and
times, which nobody sets (`spend_usd`, `created_at`, `last_used_at`), and what
follows from something else: whether a key is `expired`, how its secret begins,
whether a provider is `active`. In a body that isn't all of an answer, each of
these fields is refused: a key's `status` sent with its new name would revoke
nothing.

Two answers show what was set inside a field of their own, and that field is
what to send back: `GET /v1/admin/settings` its `settings`, and
`GET /v1/apps/{app_id}/access` its `overrides`.

### A key's `rpm_limit`

An API key has an `rpm_limit` of its own (`POST /v1/keys`, `PATCH /v1/keys/{id}`),
beside the one its limits row may have. It counts every request the key sends,
reads and lists too, and every answer says in `X-RateLimit-Limit`, `-Remaining`
and `-Reset` what is left. Only asking how a job is doing doesn't count:
`GET /v1/videos/{id}`, `/v1/models3d/{id}`, `/v1/images/{id}` and
`/v1/generations/{id}`. The SDKs do that every few seconds for each job they wait
for. A key may do it ten times as often as its `rpm_limit` says.

### Alerts

The gateway tells its operator what needs them at `alert_webhook_url`: set it on
the dashboard (Gateway → Settings) or with `PUT /v1/admin/settings`. The URL of a
Slack or a Discord webhook works as it is. `POST /v1/admin/alerts/test`, or "Send a test
alert" beside the address, sends a test alert there and answers what the receiver said.

| `type` | What it tells | Fields beside it |
|---|---|---|
| `budget.soft_limit_reached`, `budget.hard_limit_reached` | A budget reached its alert threshold, or refuses requests from now on, so much of it is spent. Once per window. (A request that costs more than the whole budget is refused without an alert, and so is any under a budget of $0.) | `entity_type`, `entity_id`, `org_id`, `spend_usd`, both budgets, `budget_reset_at` |
| `vendor.key_refused` | A vendor doesn't take a key of the gateway's own, or, with a `model`, doesn't let it use that one. | `provider`, `key` (its label or last four characters), `model`, `error` |
| `vendor.no_credit` | The account of a key of the gateway's own can't pay. | `provider`, `key`, `error` |
| `vendor.failing` | A model kept failing at its vendor, and litegen leaves it alone for a while ([circuit breaker](gateway-settings.md#the-vendor-timeout-and-the-circuit-breaker)). Without a `model`: the vendor takes no more requests on the gateway's own key. What the vendor said isn't here, since it may repeat what a customer asked for: the server's log has it, under `request_id`. | `provider`, `model`, `failures`, `for_seconds`, and of the last one `status` (the vendor's, `null` where it gave no answer), `code` ([litegen's](errors.md)) and `request_id` |
| `webhook.failing` | The receiver of a job's [webhook](#key-webhooks) never took it, and it isn't sent again. | `org_id`, `key_id`, `generation_id`, `delivery_id`, `host`, `attempts`, `error` |
| `storage.failing` | litegen's own store takes no files, so results can't be kept. | `error` |
| `alert.test` | You asked for one. | |

**Budget alerts** come once a window, and the others once an hour at most for the same
key, model, organization or store, from all replicas together. More types will come, so a receiver has to ignore the
ones it doesn't know.

**On a single-tenant gateway** the keys that the deployment's own organization saved under
Providers count as the gateway's own: they are the operator's too, and the alert says `saved under Providers` of
one. Any other organization's vendor keys are its own matter, and on a hosted gateway all of them are: no alert tells
of them.

An alert is a `POST` of JSON, with its `type` in the `X-Litegen-Event` header too, and
`at`, when it was raised. In `text`, and again in `content`, it says all of it in a
sentence for people:

```json
{ "type": "budget.hard_limit_reached", "entity_type": "key", "spend_usd": 0.5, "max_budget_usd": 0.75,
  "text": "litegen: the key 'shop' has spent $0.50 of its $0.75 budget; requests that cost more than is left are now refused." }
```

On a [hosted](hosted.md) gateway the sentence also says which organization a key,
an application, a member or an end user is of.

(Some fields left out. `allowed_mentions` keeps Discord from calling anybody whom a
name in it seems to mean.) No alert holds a prompt or a key. It is delivered as a [key's webhook](#key-webhooks)
is: it waits in the database, so a restart loses none, and a failed attempt is
sent again for about a day, until a 2xx or a `410 Gone`. Every attempt carries
the same `X-Litegen-Delivery-Id`, so a receiver can drop a repeat. An alert goes
to the URL that is set when it is sent, which may be inside the deployment's
network, and ends undelivered if there is none by then. It isn't signed: the URL
is what keeps others out, so treat it as a secret.

### Every text has a length

What somebody stores is read again, hundreds of rows at a time. So every text
that a body may have has a length: 256 characters for a name, an alias, an id or
an email address, 2,048 for a URL, and 16 KiB as JSON for the free `metadata` of
an end user or a limits row (a generation's own `metadata` has 1 KiB). A
longer one is refused before anything is saved: 400 `param_too_long`, with the
field's path in `param` and how much it may have in the message. The API's
document says each one's `maxLength`, or `x-max-json-bytes` for free JSON. What
was stored before there was a length stays as it is, and can be read.

### Lists

The lists of what is stored take `page` and `per_page`, and bring no more rows
than their largest page, however many you ask for:

| Lists | Rows on a page | Where the total is |
|---|---|---|
| Limits, end users, the operator's organizations | 500, unless you ask for fewer | `total` and `total_pages`, beside `data` |
| Generations, both logs, the audit log, a key's deliveries | 50, up to 500 if you ask | `total` and `total_pages`, beside `data` |
| What an organization or a person has few of: keys, applications, members, invitations, accounts, organizations, sessions, connected apps | 10,000, unless you ask for fewer: for nearly everybody the first page is all of it | the header `X-Litegen-Truncated: 10000 of 12345`, there only while later rows are to come |

**A row leaves out what is large.** A text of more than 16 KiB isn't in a list's
row: a generation's request with a long prompt (`metadata.request`), what the
audit log keeps of a row before and after a change, an error, what a webhook sent
and what came back, the `metadata` of a limits row or an end user that was stored
before it had a length. And a page brings 4 MiB of such texts (one of end users as
much again for their limits): a row for whose there is no room leaves them out
too, so ask for fewer rows at a time.

**A row cuts what is long and has to be there.** These end in `…` where they have
more than 256 characters: the `name` of a key, an application or an organization,
an application's and an organization's `slug`, an end user's `alias`, an `email`,
a key's `scopes`, a limits row's `budget_duration`, and in the audit log
`actor_label` and `target_id`. A URL is cut after 2,048: a key's `webhook_url` and
the `url` of a delivery. Hardly anything that is saved today is that long, but rows
from before there was a length may be.

**The row names both** in its `left_out`: `["metadata", "name"]`, say. Read that
one row by its id for all of it: `GET /v1/generations/{id}`, `GET /v1/logs/{id}`,
`GET /v1/audit/{id}`, `GET /v1/keys/{id}`, `GET /v1/end-users/{id}`, `GET
/v1/keys/{id}/webhook-deliveries/{attempt_id}`, or the limits of that key or end
user.

**Which models are allowed is always there.** A limits row without `allowed_models`
says that any model may be used, so no page leaves the list out for want of room.
Only one of more than 64 KiB, three times what all of litegen's models take, isn't
in a list. Its row then says `[]`, which allows none, and names it in `left_out`.

A row that leaves something out isn't an answer to send back: whatever a `PUT`
doesn't have, it clears, and a cut address would be saved as it is cut. So a
request with such a row is refused (400 `unknown_field`). Read the row by itself,
change it and send that.

### What the operator lets an organization use

An organization's own limits belong to its Owner, who can raise or delete them.
On a hosted gateway everybody who signs up owns an organization, and one that
stored no vendor key of its own generates on the gateway's. So the gateway's
operator sets limits beside the Owner's, with the same fields:

```sh
curl -X PUT http://localhost:4000/v1/admin/orgs/$ORG_ID/limits \
  -H "Authorization: Bearer $MASTER_KEY" -H 'content-type: application/json' \
  -d '{"max_budget_usd": 50, "budget_duration": "1mo"}'
```

- **The budget counts what runs on the gateway's own vendor keys**, at the price
  charged. What runs on the organization's own key doesn't count, and neither
  does an answer from the cache.
- **It counts what a vendor may bill the gateway for,** whether or not anybody
  got a result: a job that was cancelled while its vendor goes on with it, a
  result its vendor withheld, or that litegen couldn't fetch, read or keep, a
  call its vendor didn't answer in time. The organization's own budgets and the
  key's quota get that price back. The operator's budget gets it back only on
  the vendor's own word that it made nothing, or doesn't bill it: it turned the
  request down, the job failed, or it let go of a job that never ran. What a
  failure costs is as the vendor's documents have it. fal, say, bills no server
  error of its own, but may bill a request that its model turned down after it
  had begun, and BFL bills nothing that its moderation withheld. So `spend_usd`
  here can be more than the reports show.
- **When it is used up,** the organization still generates on vendor keys of its
  own. The gateway's are closed to it, for models priced at nothing too. A
  [model route](gateway-settings.md#model-routes) may lead to both kinds of key:
  a request the budget doesn't cover then runs on the organization's, and is
  quoted and charged what it costs there.
- **A budget of 0** closes the gateway's keys to the organization for good.
  `GET /v1/models` lists what it has no key of its own for with
  `is_available: false`.
- **`allowed_models`, `rpm_limit` and `max_parallel_requests`** hold for all its
  generations, whichever key they run on.
- **Its people see these limits and can't change them.** `GET /v1/limits` and
  `GET /v1/limits/me` list them with `entity_type` `org_cap`, and the
  organization's audit log has every change. What you note beside them
  (`metadata`) only you see. A refused generation answers with the usual codes,
  and the message says that the limit is the gateway's.

On the dashboard the operator finds them under Gateway → Organizations, and an
organization's people on its Budgets page.

**The default.** Two [gateway settings](#gateway-admin) give a budget to every
organization the operator set no limits for: `default_org_max_budget_usd`, and
`default_org_budget_duration` for its window (without one, the budget never
starts again). Its limits then say `follows_default: true`.

- **Set it before anybody can sign up,** in `litegen.yaml` under the same names,
  or as `LITEGEN__DEFAULT_ORG_MAX_BUDGET_USD` and
  `LITEGEN__DEFAULT_ORG_BUDGET_DURATION`. A default saved with
  `PUT /v1/admin/settings` takes the file's place, window and all. A window alone
  can't: it is refused with `400 invalid_settings` while no amount is saved.
- **It stays until you take it off.** A save of other settings leaves it as it
  is, and `null` takes it off: the file's then holds, if there is one.
- **A new default holds at once** for everyone who follows it, within 15 seconds
  on every replica. What they have spent stays spent. With another
  `budget_duration`, the window begins with the organization's next request, not
  at the change.
- **Limits set for one organization take the default's place, budget and all.**
  So while there is a default, a `PUT` says what of the budget: `max_budget_usd`
  is a number, or `null` for no budget at all. Left out, it is refused with
  `400 invalid_limits`. `DELETE` puts the organization back on the default, with
  nothing spent.
- **The organization a single-tenant deployment runs on** follows no default. It
  is the operator's own.
- **One sign-up, one default.** On a hosted gateway only the organization that a
  sign-up makes follows it. One that somebody makes later (`POST /v1/orgs`),
  while there is a default, starts with limits of its own, `max_budget_usd: 0`:
  it runs on vendor keys of its own until you set others, or `DELETE` them to
  give it the default too. One person can still sign up several times. Where
  anybody may sign up, only a default of 0 bounds what all of them together cost
  you.

A hosted gateway that has vendor keys, takes sign-ups and has no such default
says so in its log: when it starts, and when a save of its settings or of a
vendor's key leaves it so. While servers are upgraded one after the other, those
from before migration 058 hold no organization to any of this.

### Suspending an organization

An organization that abuses the gateway, doesn't pay, or had its keys stolen can
be stopped without deleting it:

```sh
curl -X POST http://localhost:4000/v1/admin/orgs/$ORG_ID/suspend \
  -H "Authorization: Bearer $MASTER_KEY" -H 'content-type: application/json' \
  -d '{"reason": "The invoice of November is open"}'
```

- **From its next request on,** on every replica, its keys and its people are
  refused whatever makes or changes something: 403 `org_suspended`, with the
  reason. So write the reason to them; it can be left out. Suspending it again
  changes the reason.
- **Nothing is lost.** They go on reading and downloading what the organization
  has, and may ask what something would cost. Its running jobs finish, and are
  charged.
- **Its people keep what is their own:** their account, their sign-ins, and any
  other organization they belong to. And they can take its API keys out of use
  (revoke or block them), so that a stolen one is gone before you resume it.
- **You can still change it,** with the master key: its limits, its keys, its
  members. You can delete it.
- `POST /v1/admin/orgs/{id}/resume` ends it.

`suspended` says since when and why wherever an organization is shown: `GET
/v1/orgs`, `GET /v1/orgs/{id}` and `GET /v1/auth/me` for its people, `GET
/v1/admin/orgs/limits` for you, and the dashboard's Gateway → Organizations,
which suspends and resumes one too. Both are in the organization's audit log
(`org.suspend`, `org.resume`). The organization a deployment runs on can't be
suspended. Over MCP these are the tools `suspend_org` and `resume_org`.

### Limits that somebody else set

An Owner or an Admin can limit a Member's key: its budget and models, its `token_quota` and `rpm_limit`, its expiry, its scopes. The Member
manages the key, and may tighten what somebody else set of it, and go back up to that, but not loosen it, take it off or start the budget
anew: 403 `limited_by_another`, with the field in `param`. The Owner or an Admin of the organization can, and so can whoever has the
master key. The dashboard says so at the field.

What the Member set themselves stays theirs, also when somebody else saves the key. Only what a save changes counts as set by whoever sends
it: an Owner who renames the key with all of its answer, or adds a note to its limits, sets nothing else of it, and what others had set holds
as before. Saving a value that the Member chose doesn't hold them to it. An amount is held together with its `budget_duration`, and whoever
changes that sets both amounts.

That holds one key, and a Member can make another. What a person may spend in all, signed in and with every key they own, is their
[member budget](#limits-and-budgets).

### Blocking and revoking a key

A **block** stops a key until someone lifts it: `POST /v1/keys/{id}/block`, or
`PATCH /v1/keys/{id}` with `is_active: false`. litegen remembers who made it.
(A PATCH that sends the `false` of a key that is blocked already blocks nothing
anew. `POST …/block` does: the block is yours then.)
On your own key you lift only a block of your own: somebody else's answers
`403 blocked_by_another`, unless you are the org's Owner. On a key that isn't
yours you lift any block, if you may write it: the Owner and the Admins of the
org may, and the master key. An API key acts for the person it belongs to here
too.

A **revoke** (`DELETE /v1/keys/{id}`) is for good. Unblocking the key, setting
`is_active: true` or rotating it answers `409 key_revoked`: make a new key.
The master key may block and revoke the keys of any org.

`status` on each key says which it is: `active`, `blocked`, `expired` or
`revoked` (`revoked_at` says when).

## End users

Send `x-litegen-end-user: <id>` with a generation to attribute it to one of
your customers. An id is 1 to 256 characters of any alphabet, sent as UTF-8
(`josé` and `jose` are two end users), and is registered the first time it is
seen. A blocked end user gets **403 `end_user_blocked`**. `x-litegen-tags: a,b`
tags a request for spend reporting: at most 20 tags, each at most 64
characters. Your app's own key may send both. Setting a customer up beforehand,
with a budget, or blocking one takes a key with the `admin` scope, and reading them
`read`. A header litegen can't read, or one over these limits, is a **400
`invalid_end_user`** or **`invalid_tags`** before anything runs, never left
out: a request that seemed to be for nobody would pass its end user's block
and budget.

| Endpoint | |
|---|---|
| `GET/POST /v1/end-users` | List (newest first, a page at a time) or create (optionally with `limits`) |
| `GET/PATCH/DELETE /v1/end-users/{id}` | Read, update alias/blocked/metadata (a field left out stays; `null` clears the alias or the metadata; a `metadata` you send replaces the old one whole), delete |
| `POST /v1/end-users/{id}/block`, `/unblock` | Blocking an id never seen before registers it as blocked |
| `GET/PUT/DELETE /v1/end-users/{id}/limits`, `POST …/reset` | Per-end-user budget |

**The default budget.** The gateway settings `default_end_user_max_budget_usd`
and `default_end_user_budget_duration` give one to every end user without limits
of its own, in the same way as [an organization's](#what-the-operator-lets-an-organization-use):
its limits say `follows_default: true`, a new default holds for it at once, and
what it has spent stays spent. Limits set for one end user take the default's
place, budget and all. So while there is a default, whoever sets them (`PUT
/v1/end-users/{id}/limits`, or `limits` in `POST /v1/end-users`) says what of the
budget: `max_budget_usd` is a number, or `null` for no budget at all. Left out,
the request is refused with `400 invalid_limits`. Before migration 058 an end
user was given a copy of the default when first seen. Such a copy can't be told
from a budget somebody set, so it stays as it is: `DELETE
/v1/end-users/{id}/limits` puts that end user on the default.

## Spend

| Endpoint | |
|---|---|
| `GET /v1/spend/report?group_by=` | Spend and request counts grouped by `hour`, `day`, `model`, `provider`, `media_type`, `status`, `org`, `app`, `key`, `user`, `end_user` or `tag` |
| `GET /v1/spend/logs` | The attributed request log, paged, with why a request failed |
| `GET /v1/logs` | The same requests, with their `metadata` and all of an error; also as CSV (`format=csv`) |

A report lists at most 1,000 groups: the latest hours or days, or the groups
that cost most. `truncated` says that some were left out; `total_requests` and
`total_cost_usd` count every request either way.

Both under `/v1/spend` take `from`/`to` (RFC 3339 or `YYYY-MM-DD`) and filters on
`app_id`, `key_id`, `user_id`, `end_user`, `model`, `provider`, `tag` and `status`;
the log also `id`, one request. Results are scoped to the caller's org, and an
app-bound API key only sees its own app. The platform admin (the hosted master
key) sees every org, or one org via `org_id`. `GET /v1/logs` takes the same
filters but `app_id`, and `media_type` and `metadata[<key>]` too. `GET /v1/stats`
takes `metadata[<key>]`: for somebody who reads only their own requests, it then
counts those alone.

A filter that can match nothing is refused with 400, so that a misspelt one never
reads as "nothing failed", and the message says what there is: `status=error` is
`invalid_status`, `provider=opneai` is `unknown_provider`, and a model that litegen
doesn't have is `unknown_model`. A provider or model it no longer has is found as
long as a request names it. `key_id` and `user_id` take the `id` that the rows have;
a key's public id is `invalid_key_id`, a person's e-mail address `invalid_user_id`.

**Over every organization** (the hosted master key, without `org_id`), a row by `app`, `key`,
`user` or `end_user` says whose it is: `org_id`, and `org_name`. Two organizations may each
have an end user `42`, and then each has a row.

**Names beside ids.** A report by `key`, `user`, `app` or `org` has the `name` of
each group beside its id, one by `end_user` the end user's alias. The logs have
`key_name` and `user_email`, the spend log `org_name` and `app_name` too. A name
goes to whoever may read it where it comes from, and is `null` for everybody else
and once what it names is gone:

- a key's: to an Owner, an Admin and a key with the `admin` scope; to a Member for
  their own keys; to a key for itself;
- a person's e-mail address: to the members of their organization and to a key
  with the `admin` scope, while that person is a member;
- an application's: to the members, and to a key for its own;
- the master key reads them all.

**Why a request failed** can repeat a few words of it. So the spend log, which
everybody in the organization reads, has the `error` only of requests that its
reader finds in `GET /v1/logs`: a Member, a Viewer and a key of theirs, their own.
It has at most 2 KB of it.

**The operator of a hosted gateway** names the organization: `org_id` on `GET
/v1/logs`, `GET /v1/logs/{id}`, `GET /v1/stats` and `GET /v1/generations` reads its
rows with the master key: whose each was, when, for what model, what it cost, how
it ended and at most 2 KB of why it failed. What was asked for and what came of it
stay the customer's: no prompt, no parameters, no `metadata`, no picture and no
link to one. Nor does `metadata[<key>]` narrow those rows, or count them, for the
master key (403 `forbidden`). `GET /v1/spend/logs?id=` finds a request by the id a customer quotes,
whichever organization's it is.

### What stays of a deleted application

Its requests leave the logs, with what they asked for and who asked. What they came to stays
in `GET /v1/spend/report`, added up by day, model, provider, medium and status, and a whole
deleted organization's stays for the operator. `GET /v1/stats` has it for the operator, who
asks by `org_id`; anybody else reads one application's figures there.

- A report by one of those, or by `org`, has them in its rows. One by `hour`, `app`, `key`,
  `user`, `end_user` or `tag` has them in a row of its own, with `group: null` and
  `deleted: true`.
- A filter on an application, a key, a person, an end user or a tag leaves them out, since
  nobody knows any more whose they were. So a report can count more requests than the logs
  still list.
- Only their day is known, not the hour. A report that begins or ends within a day (days in
  another time zone, say) has all of that day if its noon, in UTC, is within the report, and
  none of it otherwise.
- `logs.retention_days` deletes them too, that many days after their day.

A job that still runs when its application is deleted is cancelled, and gives back what it was
charged, as [any other](api.md#cancel). A request that ends after the delete counts at what it
was charged.

### The request log

A request's log row, and its artifact (`GET /v1/logs/{id}/artifact`), are
written before it answers, on a task a caller who hangs up can't cut: a
process that stops or dies after answering keeps the record of every request
it billed. An image answered from the cache has a row of its own too, at what
it was charged (the cached answer's price, or nothing with `cache_charge_hits:
false`), and its `cache_hit` is true, in `GET /v1/logs`, its CSV (the last
column) and `GET /v1/spend/logs` alike; on every other row it is false
([gateway settings](gateway-settings.md)). The artifact holds no copy of an image: it links
to the file that litegen kept (`output_kind: "url"`), or names the generation that
an answer from the cache came from (`output_kind: "generation"`, the id in
`output_value`), and `DELETE /v1/generations/{id}` of that generation deletes it
too. Only of an image that no file could be kept of does it hold up to 2 MiB
(`b64`).

**Keeping the request log.** litegen keeps it for good unless `logs` in
`litegen.yaml` says otherwise. The hourly retention sweep then deletes, on
the database's clock:

- a request's log row, with its spend tags, `logs.retention_days` after the
  request (`LITEGEN__LOGS__RETENTION_DAYS`), and what [deleted applications](#what-stays-of-a-deleted-application)
  came to on that day;
- its artifact (prompt, params and the link to the output) after
  `logs.artifact_retention_days` (`LITEGEN__LOGS__ARTIFACT_RETENTION_DAYS`),
  or else after `logs.retention_days`. `GET /v1/logs/{id}/artifact` then
  answers 404, while the row can stay.

Both are 0 unless set, which keeps everything; each takes 0 to 36500 days,
and litegen refuses to start with artifact days above a nonzero
`retention_days`. Spend reports and the request log read only the rows
kept: `GET /v1/spend/report`, `GET /v1/spend/logs`, `GET /v1/logs` and `GET
/v1/stats` (the dashboard's Overview, Logs and Spend pages) cover the last
`retention_days` at most, whatever `from` asks for. Budgets don't depend on
the log (each keeps its own running spend), and generations
(`GET /v1/generations/{id}`) are never deleted with it ([runbook](RUNBOOK.md#database-growing-what-grows-and-how-to-bound-it)).

## Gateway admin

These endpoints are for the platform admin only, plus owners/admins and
`admin`-scope keys in single-tenant mode. Changes apply to the next request and
are stored, then re-applied at boot. Settings and routes reach every replica
within 15 s.

| Endpoint | LiteLLM | |
|---|---|---|
| `GET/POST /v1/admin/models` | `/model/info`, `/model/new` | List every model, or those of a `provider`, a `media_type`, a `source` (`catalog`, `runtime`) or that are switched off (`disabled=true`). Add a model at runtime. The body is a `models/*.yaml` row and goes through the same validation. The vendor model called is the part of the id after `<provider>/`. |
| `GET/PUT/PATCH/DELETE /v1/admin/models/{id}` | `/model/update`, `/model/block`, `/model/delete` | `PATCH {disabled}` hides any model, catalog or runtime. Catalog models are otherwise read-only. |
| `GET /v1/admin/providers`, `GET/PUT/PATCH/DELETE /v1/admin/providers/{name}` | `/credentials` | Set keys, `api_base`, `model_mapping`, headers, options or `enabled` ([provider-config.md](provider-config.md)); a header litegen can't send is a 400 `invalid_provider_config`. `PUT` replaces the settings; `PATCH` changes only the fields it sends, `null` clearing one, and keeps the rest (the dashboard's Configure form saves this way). A key left out keeps its stored value; so does one sent blank in a `PUT` or `null` in a `PATCH`, while a `PATCH` that sends it as `""` removes it (the env/YAML key applies again). Keys are AES-GCM encrypted at rest and only shown as `…last4`. Extra header values are shown by name only; with `encrypt_provider_credentials` on they are encrypted at rest too, with the user info of URLs ([provider-config.md](provider-config.md#credentials-at-rest)). Unset fields fall back to the env/YAML config. In-flight jobs keep the instance they started with. |
| `POST /v1/admin/providers/{name}/check` | — | Ask the vendor whether it takes the gateway's key, with a request that costs nothing ([provider-config.md](provider-config.md#checking-a-key)). |
| `POST /v1/admin/providers/import-keys` | — | Copy provider keys from a file the operator listed in `provider_key_files` into the database, encrypted, without showing them ([provider-config.md](provider-config.md#importing-keys-from-a-file)). `dry_run` first. |
| `GET/PUT/DELETE /v1/admin/routes` | router settings, fallbacks | Model routes: which deployments serve a model, the model each one runs, and fallback, weighted round robin, lowest cost or lowest latency between them; rate limits and caching ([gateway-settings.md](gateway-settings.md#model-routes)). A route that couldn't work is a 400 `invalid_routes` with the reason |
| `GET/PUT /v1/admin/settings` | `/config/update`, the UI's caching and router settings | `cost_markup_percent`, `alert_webhook_url`, the default budgets of [organizations](#what-the-operator-lets-an-organization-use) and [end users](#end-users), stored-file access ([docs/storage-access.md](storage-access.md)), the cache, retries, vendor timeout and circuit breaker ([docs/gateway-settings.md](gateway-settings.md)), and `encrypt_provider_credentials`, which encrypts the credentials in runtime provider configs at rest; each save stores every config again as it says. A save that leaves it out keeps it, as it keeps the default budgets and unlike the other fields ([provider-config.md](provider-config.md#credentials-at-rest)). The answer's `limits` gives each numeric setting's allowed range |

A change's audit entry says what it left (`after_json`) and what it replaced
(`before_json`). The audit log never keeps a secret these endpoints take. A
provider change's entry keeps each extra header's name, with `[redacted]` for its value. A
settings change's entry shows `[redacted]` for `alert_webhook_url`, since a
webhook URL can carry its secret in the path or in the host. Only
`GET /v1/admin/settings` shows the whole URL. Of a key's `webhook_url`, whose webhooks are signed, an entry has the
host; whoever may read the key sees all of it there. An `api_base`'s user info
(`https://user:pass@host`), and that of a URL in `options`, shows as
`[redacted]` in the provider view and in the entry. A settings save that
switches `encrypt_provider_credentials`, or stores configs again, adds a
`provider.encrypt_credentials` or `provider.decrypt_credentials` entry with
how many configs it stored again and their names.

Runtime models are refused for `fal`, whose adapter maps model ids through a
fixed endpoint table. Add fal models to `models/fal.yaml` instead.

## People: invitations, roles and reset links

On [accounts.md](accounts.md), with the calls: [inviting people](accounts.md#inviting-people),
[who may act on whom](accounts.md#who-may-act-on-whom) and
[passwords and reset links](accounts.md#passwords).

## Audit log

`GET /v1/audit` lists the entries of the org the caller acts in, as JSON or
as a CSV export (`?format=csv`). `actor` narrows it to what one of them did: a
person by their account's id, which finds what they did with their keys and under
an earlier address too (of entries from before litegen kept the id, those under the
address they have now), or by the e-mail address they had then; a key by its id;
`master-key`; or `system` for litegen itself. `target_id` narrows it to what was
done to one thing: a key, an account, an application, by its id. `action`, `from`
and `to` go with either.

An entry about something that is gone names it: `before_json` has a removed
member's or a deleted account's e-mail address and role, a revoked or blocked
key's name and public id, a deleted application's or organization's name, a
deleted generation's model, and who owned an organization before a transfer. An
entry from before litegen did so has the id alone.

An export holds up to 10,000 entries, the newest first; with more, `X-Litegen-Truncated`
says how many there are, and `page=2` has the next. In this one and the request log's, a
text that a spreadsheet would take for a formula (it begins with `=`, `+`, `-` or `@`) has
an apostrophe before it: what a customer calls a key isn't to run on your computer. What is large isn't in a
list's row nor in an export's, whose column `left_out` names it
([lists](#lists)): `GET /v1/audit/{id}` reads one entry whole. A
signed-in person needs `audit:read` (Owners and Admins); a key needs the
`admin` scope. An entry about an org's object (its budget, a key, an end
user, a member) is filed under that org, whoever made the change, so its
admins see the master key's changes to it too. So are the org's own changes
and its apps': `org.create`, `org.update`, `org.allowed_models.update`,
`org.app.create`, `org.app.update`, `app.allowed_models.update`,
`app.access.update`, `app.storage.update` (the bucket, never its secret) and
`app.storage.delete`. A person connecting GitHub or Google, or taking one off,
is `account.connect` and `account.disconnect`, in each org they belong to.

In hosted mode the master key acts in no org. Its changes to the gateway
(models, providers, routes, settings) and to accounts (`/v1/users`) concern
no org, and so does an account change by a person who belongs to none.
These entries are filed under no org and have no `org_id`. Only the master
key reads them, at the same endpoint; an org's members never see them. In
single-tenant mode they are filed under the default org, whose Owners and
Admins run the deployment, and the master key reads that org's log.

Deleting an org deletes its log. The entry that says who deleted it
(`org.delete`) is written with the delete and filed the same way: under no
org in hosted mode, under the default org in single-tenant mode.

In either mode the master key reads any one org's log, or one entry of it, with
`?org_id=`, as the spend endpoints take it. Anyone else may name only the org they act in;
another is a 403.

An entry's `actor_user_id` is the account behind it, of a signed-in person or of
the key's owner: it stays when their address changes. Its `actor_label` is a
signed-in person's email, an API key's id,
`master-key` for the master key or `system` for LiteGen itself (a budget
alert). Since 2026-11-15 an account's email must be an address, so no new
account reads as `master-key` or `system`.

Versions before 2026-11-15 filed the hosted master key's entries under the
default org. A hosted start moves them out of it
([what moves](upgrading.md#operator-entries-in-the-default-orgs-audit-log)).

## Not carried over

- **LLM-only features:** guardrails, MCP, prompts, vector stores,
  fine-tuning, files, pass-through endpoints, tokens-per-minute limits.
- **Enterprise-only in LiteLLM, not built here:** IP allowlists,
  per-key route allowlists, SSO/SCIM, tag budgets, temporary budget increases,
  per-model budgets on a key.
- **Already covered by existing endpoints:** keys (create/rotate), users,
  invitations, orgs, members, audit log and cache.
