# Gateway settings: cache, retries, timeouts

These settings are the ones you tune while litegen runs: the response cache,
retries, the vendor timeout and the circuit breaker. Set their defaults in
`litegen.yaml`, then change them live from the dashboard (Gateway →
Settings) or the API. A live change is stored in the database, applies to the
next request, and reaches every replica within 15 seconds. This is how
LiteLLM's proxy treats its `litellm_settings` and `router_settings`.

What litegen does with stored outputs (`storage_access`: keeping, retention,
links and who may open them) is set the same way. It has its own guide:
[docs/storage-access.md](storage-access.md). Which vendors serve a model, and
in what order, is set beside them: [Model routes](#model-routes). So are the
budgets of organizations and end users that have none of their own
(`default_org_max_budget_usd`, `default_end_user_max_budget_usd`):
[Limits and budgets](management-api.md#what-the-operator-lets-an-organization-use).

## The settings

Each one: the value stored in the database, else `litegen.yaml`'s.

| setting | `litegen.yaml` | API and database (`/v1/admin/settings`) | default | LiteLLM |
|---|---|---|---|---|
| cache image answers | `cache.enabled` | `cache_enabled` | off | `litellm_settings.cache` |
| how long an answer is kept | `cache.default_ttl_seconds` | `cache_ttl_seconds` (1–604800) | 3600 | `cache_params.ttl` |
| how many answers are kept | `cache.max_items` | `cache_max_items` (1–1000000) | 10000 | (in-memory size) |
| about how much memory they may take, in bytes, per replica | `cache.max_bytes` | `cache_max_bytes` (1048576–68719476736) | 268435456 (256 MiB) | — |
| charge a cache hit the cached answer's price | `cache.charge_hits` | `cache_charge_hits` | true | (hits are free) |
| retries after the first try | `retries.max_retries` | `retry_max_retries` (0–5) | 2 | `router_settings.num_retries` |
| longest first wait | `retries.backoff_ms` | `retry_backoff_ms` (0–60000) | 500 | `retry_after` |
| longest wait of all | `retries.max_backoff_ms` | `retry_max_backoff_ms` (≤ 60000) | 10000 | — |
| one vendor call's time limit | `server.vendor_timeout_secs` | `vendor_timeout_seconds` (5–3600) | 120 | `router_settings.timeout` |
| failures in a row that open the breaker of a model | `circuit_breaker.threshold` | `circuit_breaker_threshold` (1–1000) | 5 | `allowed_fails` |
| how long it stays open | `circuit_breaker.open_for_seconds` | `circuit_breaker_open_for_seconds` (1–3600) | 30 | `cooldown_time` |
| the budget of an organization you set no limits for, in USD on the gateway's vendor keys | `default_org_max_budget_usd` | `default_org_max_budget_usd` | none | — |
| its window | `default_org_budget_duration` | `default_org_budget_duration` (`30d`, `1mo`) | never starts again | — |
| the budget of an end user with no limits of its own, in USD | `default_end_user_max_budget_usd` | `default_end_user_max_budget_usd` | none | `litellm_settings.max_end_user_budget` |
| its window | `default_end_user_budget_duration` | `default_end_user_budget_duration` | never starts again | — |

```yaml
cache:
  enabled: true
  default_ttl_seconds: 3600
  max_items: 10000
  max_bytes: 268435456
retries:
  max_retries: 2
  backoff_ms: 500
  max_backoff_ms: 10000
server:
  vendor_timeout_secs: 120
circuit_breaker:
  threshold: 5
  open_for_seconds: 30
```

litegen refuses to start when `litegen.yaml` or a `LITEGEN__*` variable
doesn't load, for example a value outside these ranges or an unknown key under
`retries`. It no longer falls back to its defaults, which would silently drop
everything the config set.

**At runtime**, as the gateway admin:

```sh
curl -X PUT http://localhost:4000/v1/admin/settings \
  -H "Authorization: Bearer $MASTER_KEY" -H 'content-type: application/json' \
  -d '{"cache_enabled": true, "cache_ttl_seconds": 600, "retry_max_retries": 3}'
```

- **`PUT` replaces every setting:** a field you leave out goes back to
  `litegen.yaml`'s. Send the others you keep along with it; the dashboard
  does. A field there is no setting for is a 400 `unknown_field`.
- **But for a few, which stay as they are when you leave them out:** the default
  budgets with their windows (`default_org_…`, `default_end_user_…`) and
  `encrypt_provider_credentials`. Without the first, whoever signs up could
  spend your vendors' credit without end. `null` takes one off. A default budget
  counts with its window: one saved here takes the place of both of the file's.
  So a new window goes with an amount: while none is sent or stored, it is a 400
  `invalid_settings` that names the amount to send.
- **A stored setting a replica can't read changes nothing on it.** During an
  upgrade a newer replica may store a choice an older one doesn't know: the
  older one keeps what it has, logs which row it can't read, and goes on
  taking every other change. One that starts then refuses to
  ([RUNBOOK](RUNBOOK.md#proxy-refuses-to-start-the-settings-saved-through-its-admin-api)).
- **A value out of range is a 400.** The answer, and
  `GET /v1/admin/settings`, give each numeric setting's range in `limits`,
  both ends allowed, so a client reads them rather than keeping a copy:
  `"limits": {"cache_ttl_seconds": {"min": 1, "max": 604800}, …}`. They cover
  the settings above, `cost_markup_percent`, and the stored-file access's
  `storage_access_signed_url_ttl_seconds` and `storage_access_retention_days`.
- **The answer, and `GET /v1/admin/settings`, show what is in force:**
  `effective_cache`, `effective_retries`, `effective_vendor_timeout_seconds`,
  `effective_circuit_breaker`, `effective_default_org_budget` and
  `effective_default_end_user_budget`. `cache_entries` is how many answers this
  replica's cache holds now. With Redis it counts the replica's own memory,
  not the shared tier behind it.

## The cache

The cache holds image answers, in memory, on each replica. With Redis set
(`docs/scaling.md`) it also has a shared tier behind each replica's own, so an
answer cached on one replica is a hit on the others. Video and 3D are jobs
and are never cached. An answer is keyed by the caller's app (or org)
and by every field of the request, reference images included (a multipart one
by its bytes), so two tenants never share one.

A hit hands back an earlier generation's image, so it's keyed narrower for
callers who couldn't read that generation:
- under `signed` or `private` with `owner_scope: key`, by the API key too;
- for a person without `generation:read:any`, such as a Member or Viewer, by the
  person: signed in, and with each key of theirs.

Those callers then share fewer hits, which means more vendor calls.

**Its size.** Each replica's cache keeps at most `max_items` answers in
about `max_bytes` of memory, whichever limit is reached first; the least
used answers go first. An answer weighs about its JSON size: a link answer is a
kilobyte or two, but a `b64_json` answer carries its image, megabytes each
(with no object storage every answer carries it, whatever `response_format`
asks for). At the 256 MiB default
that is about 90 answers of 2.8 MB, or many thousands of link answers;
raise `max_bytes` to keep more. The byte bound is approximate: the cache
settles its writes in batches, so a burst of large answers can be over it
for a moment. An answer larger than the whole budget is never kept, and
once the cache is full a new large answer gets in only if it has been asked
for more often than the answers it would push out.

- **A model route can decide for its own models.** A route's
  `cache_enabled` turns the cache on or off for the models it matches,
  whatever the gateway's setting. Its `cache_ttl_seconds` sets how long
  their answers are kept. What it leaves out is as the gateway's settings
  say. Routes are set with `PUT /v1/admin/routes`, or in `model_routes` in
  YAML, where the two are `cache: { enabled: true, ttl_seconds: 600 }`.
- **A request can opt out** with `Cache-Control`, as LiteLLM's `cache`
  request param does:
  - `no-cache` answers fresh, and the fresh answer is cached;
  - `no-store` never caches the answer (a cached one may still be served);
  - both together leave the cache untouched.
- **A request that keeps nothing** (`keep_outputs: false`, or
  `X-Litegen-Keep-Outputs: false`) is neither looked up nor cached: holding
  its image would be keeping it.
- **Every image answer says what happened:** `X-Litegen-Cache: hit`, `miss`
  or `bypass` (the cache is off for that model, the request said
  `no-cache`, or it keeps nothing).
- **What a hit costs** is `cache_charge_hits`'s call (`cache.charge_hits`).
  A hit answers with the earlier generation (its `id` and its files).
  - On (the default), it is charged that answer's price against the key's
    quota and budgets, as a fresh answer would be.
  - Off, it is free, as in LiteLLM: nothing is taken from the quota or the
    budgets, so one with nothing left is answered too, and its answer's
    `usage` says 0.
  - Either way it has a row of its own in the request log (`GET /v1/logs`,
    `GET /v1/spend/logs`, spend reports), under an id of its own, at what it
    was charged, with `cache_hit: true`. Every other row says `false`.
  - Its artifact (`GET /v1/logs/{id}/artifact`) keeps no copy of the image:
    `output_kind` is `generation`, and `output_value` the earlier
    generation's id. The image is kept once, by that generation, and
    deleting that generation deletes the artifact too (its log row stays).
- **A deleted generation is never served.** Before a hit is served, litegen
  reads the earlier generation. Once its files are deleted (`DELETE
  /v1/generations/{id}`, or the app's `retention_days`), or its row is gone,
  the answer is dropped from this replica's memory and from the shared tier,
  and the request is a miss the vendor answers (`X-Litegen-Cache: miss`).
  Another replica's own copy is dropped the same way at its next lookup of
  that request, or expires with its time to live; it is never served
  either. If the database can't be read, the answer is dropped too, and the
  vendor answers.
- **A fresh answer enters the cache once its generation is recorded**, so a
  hit always has its row behind it. An identical request that arrives while
  the first is still with the vendor, or still being recorded, is a miss of
  its own (the cache doesn't merge requests in flight); it never drops the
  first one's answer.
- **Live changes:**
  - turning the cache off empties it, and a request that was already with
    the vendor doesn't store its answer when it comes back (nor does one
    whose route turned its cache off meanwhile);
  - turning it on empties it too, so nothing cached before (by routes with
    their own cache settings, or left by a switch-off that couldn't reach
    Redis) is served;
  - a new size starts it again, empty;
  - a new TTL applies to answers kept from then on.
- **Clearing:** `DELETE /v1/cache`, or "Clear cache" on the dashboard. With
  Redis it clears every replica: the shared tier is emptied, and the other
  replicas empty their own memory within about a second (at the latest, at
  their next 15 s refresh). Turning the cache off or on empties both tiers
  the same way. A new size resizes each replica's own cache only. When the
  shared tier can't be cleared (Redis can't be reached), `DELETE /v1/cache`
  empties this replica only and answers 503 `cache_clear_incomplete` with
  `Retry-After: 1`: retry once Redis answers. Turning the cache off or on
  still answers 200 then, since the setting reaches every replica through
  the database.
- **The shared tier:**
  - an answer keeps the time to live it was cached with;
  - an answer larger than 256 KiB (a `b64_json` image, usually) stays on the
    replica that made it;
  - if Redis can't be reached, the cache works from each replica's memory
    alone and never delays or refuses a request.
- **Counters:** `/metrics` counts lookups as
  `litegen_cache_requests_total{result="hit"|"miss"}`. An answer dropped
  because its generation was deleted counts as a miss.

## Retries

When a vendor turns a call away with an error worth retrying (a 429, a 408, a
5xx), litegen tries again, up to `max_retries` more times. It waits before
each try:

- **The wait is random**, between 0 and the longest wait for that try: the
  first backoff, doubled each retry, never more than the longest backoff.
  This is "full jitter" (AWS Architecture Blog, "Exponential Backoff and
  Jitter"), which keeps many callers from retrying in step.
- **A vendor's `Retry-After` is a floor** (seconds or an HTTP date, on a
  429): litegen waits at least that long. If the vendor asks for longer than
  the longest backoff, litegen doesn't wait at all. The request fails with
  the vendor's answer and its `Retry-After`, so your client backs off instead
  of litegen holding the request open.
- **Another key comes first.** Where a provider has several keys and the vendor
  turns a call down for the one it came on, the next key is asked at once
  ([provider-config.md](provider-config.md#api_key-api_keys)). That isn't one of
  these tries, and no setting turns it off.
- **Never retried:**
  - a call that ran out of time, since the vendor may still finish, and
    bill, the job. A gateway in front of the vendor that gave up waiting (a 504,
    Cloudflare's 524) says no more than that, and neither does an error with
    which the vendor leaves open whether it took the call;
  - a job the vendor already accepted;
  - a refusal of the request itself (a 400, a content filter), or of the
    provider's last key.

  None of these is a setting.
- **A model route's deployments** keep their own `max_retries`, with the
  same waits.

## The vendor timeout and the circuit breaker

- **The vendor timeout** limits one call to a vendor, 120 s by default. A
  call that runs out of time is answered `504 vendor_timeout` and never sent
  again. A change applies to the next call.
  - Image models whose vendor works in the background
    ([the list](async-images.md)) are polled until the timeout, so raise it
    for a slow model.
  - A model that answers only when the image is done has nothing to poll, so a
    call that outlasts the timeout is lost. HiDream on TokenHub
    (`tokenhub/hidream-image-o1-1.5`) usually takes 30 to 120 s, and Tencent
    asks for a client timeout of 300 s or more. Alibaba's Qwen-Image models
    answer this way too, slower with `prompt_extend_mode: agent`, and Alibaba
    advises "a sufficiently large client timeout" without giving a time.
  - A job the vendor is still running at the timeout is delivered later: the
    504 names the generation it goes to, and the poller finishes it
    ([async-images.md](async-images.md)).
- **The circuit breaker** stops calling a model at its provider after
  `threshold` failures in a row, for `open_for_seconds`, with a model route or
  without. Each model has its own count: one that is down says nothing of the
  others its provider has, hundreds on a hub such as fal. (On a model route
  it is the model that a deployment runs.) Then calls go through again,
  as LiteLLM's cooldown does: the first failure after the window opens it
  for another window, and a success clears it, so the count starts again.
  A success that comes back during the window (from a request sent before
  the breaker opened) changes nothing, so a window always runs its full
  length. A new threshold counts from the next failure; a new open time
  applies to the next check, including breakers already open. Breaker state
  is per replica without Redis; with Redis set, the replicas share it.
  - **What counts as a failure:** a vendor answer of 5xx or 408, no answer
    at all, a timeout, and a finished image whose host is down. Then what is
    wrong with the gateway's own key at a provider: the vendor refuses it, its
    account can't pay, or it was sent all it takes for now. That says something of
    the key only, so it is counted for the key, whichever model was called, and
    of a pool only where none of its keys could be used. It stops the calls on
    them to every model of that provider, and an org with a key of its own goes
    on being served.
  - **What doesn't:** a refusal of one caller's request, by the vendor (any
    other 4xx, such as a moderation 422, or a verdict such as moderation
    without a status) or by litegen's adapter before any call (a combination
    the model can't make); an account that may not use one model; and whatever is
    wrong with an org's own key (BYO). One tenant's bad requests, revoked key, unpaid account
    or spent rate limit never cut a provider off for everyone. On a model
    route, each deployment is judged by the credential it used. Nor does a
    caller's shorter wait (`Prefer`, [async-images.md](async-images.md))
    running out while the vendor runs the job.
  - **When no vendor was called,** the answer says whether to retry. Without
    a route a request has one deployment, its model's own provider:
    - every breaker open: `503 circuit_open`, `retryable: true`, with
      `Retry-After` the seconds until the first breaker closes;
    - every deployment at its `rpm_limit`: `503 route_rate_limited`, with
      `Retry-After` the seconds until the first may be sent a request again.
      With breakers open too, `circuit_open`, for whichever comes first. Where
      Redis counts them, doesn't answer, and litegen
      [fails closed](scaling.md), `503 rate_limit_unverifiable`;
    - a deployment that runs a model of its own takes the request's images in
      that model's form, a copy more. When that can't be had just now, and
      there is nobody else to ask, the answer has `Retry-After: 1` and says why:
      `503 server_at_capacity` (there is no room for it), `503
      source_unavailable` (the store that has the image, or is to keep it for a
      vendor that takes only links, doesn't answer) or `503 hook_failed` (a
      `file_access` hook failed);
    - every provider missing: `400 provider_not_configured`; a retry can't
      help. When no deployment can be served at all (neither the org nor the
      gateway has a key for its provider that makes the model's kind of
      output, or the key lacks
      [what the model it runs needs beside it](provider-config.md#what-a-model-needs-beside-the-key)),
      the request is refused before anything is reserved, whatever
      serves the model's own provider: a route sends its models to its
      deployments only;
    - a provider missing, and every other deployment refused the request: that
      refusal, `400 request_unsupported`, which names the missing one too;
    - any other mix, such as one breaker open and one provider missing, or
      a refusal after a skipped deployment (which may serve the request once
      its breaker closes): a `502` with `retryable: true` that names why
      each deployment didn't serve it;
    - every deployment refused the request, with none skipped, or runs a
      model that can't make it: the 400 `request_unsupported`, with the
      reasons. A deployment that can't make it leaves the answer to the
      others.

    None of these spends the `Idempotency-Key`. A deployment whose vendor
    was called and failed is answered with that vendor's failure instead.
    That spends the key only where it is the last word on the request: the
    vendor said no to it, or may have made it and bills it. A 429 or a 5xx of
    the vendor's (`retryable: true`) leaves the key for the next try, and so does
    a vendor account that can't be used (`424`), until it is put right.

## Model routes

A route says which deployments serve a model. Set them in `model_routes` in
YAML, with `PUT /v1/admin/routes`, or on the dashboard (Gateway → Routes). They
apply to image and video generations; segmentation and 3D models always go to
their own provider.

```yaml
model_routes:
  - model: "openai/gpt-image-2.6-flare"   # an id, `<provider>/*` or `*`; the first match wins
    strategy: fallback
    deployments:
      - provider: openai
      - provider: fal
        model: "fal/gpt-image-2.6-flare"  # optional here: fal has it under this name
        weight: 1                 # its share under weighted_round_robin, 1 to 10000
        max_retries: 2            # 0 to 100
        timeout_seconds: 120      # 1 to 86400
        rpm_limit: 60             # requests a minute; 0 is no limit
```

- **What a deployment runs:** the model it names, one of its own provider's.
  Without `model`, it runs the one that was asked for when that is its own, or
  when its provider's `model_mapping` says what it calls it; else its
  provider's model of the same name (`fal/flux-dev` for `bfl/flux-dev`). The
  request is held to the params of the model that runs, and goes out in that
  one's form. A deployment whose model doesn't take the request is passed
  over; with `strict` off, what the model doesn't take is dropped and named in
  `X-Litegen-Dropped-Params`. An operation on a `source_video` runs only on the
  model that was asked for.
- **Whose key a deployment runs on:** the calling organization's own for that
  deployment's provider, when it stored one, else the gateway's. A key for one vendor
  never goes to another vendor's deployment.
- **A route decides who serves its models.** One is served when any of its
  deployments can be, even when nothing serves the model's own provider, and quotes and
  `is_available` in `GET /v1/models` say the same. When none can be, the request gets `400
  provider_not_configured`, naming the route's providers, before anything is reserved.
- **`strategy`** says which is tried first; the others follow if that one fails.
  - `fallback` (the default): in the order they are listed.
  - `weighted_round_robin`: each has its share of the requests, by `weight`.
  - `lowest_cost`: the one whose model costs least for this request.
  - `lowest_latency`: the one that has answered fastest, averaged over its last
    16 answers of the past 10 minutes. One with none gets a request now and
    then, so a slow or a new one is timed again.
- **The next deployment is tried** after a failure that may pass, a refusal, an
  open circuit breaker or a limit that is reached. After an image's job too,
  while its request waits for it, when the vendor says that it came to nothing
  and doesn't bill it: it failed, or, at the vendors whose terms say so, its
  result was withheld. (A clip's request is answered as soon as a vendor has the
  job, so a job that fails later isn't handed on.) Never once a vendor may
  have made what was asked for: not after a timeout, its own gateway's (a 504)
  included, a connection that broke off, an answer that names no job and no
  image, an image whose link doesn't work, or one that was withheld by a vendor
  that bills it, or doesn't say that it won't. The request ends there, so that
  nobody pays for it twice. What a client waits (`Prefer: wait`) is one wait,
  however many deployments are tried in it.
- **The price** is that of the model that ran. A quote gives the price of the
  deployment a request would go to first just now, and names its model in
  `breakdown.model`: one whose circuit is open or whose `rpm_limit` is reached is
  passed over, unless no other can serve. A key's quota and a budget must cover the dearest one that
  can serve the caller, so that a fallback never spends past them; what isn't
  used is given back. What the gateway's operator lets an organization use must
  cover the dearest on the gateway's keys. Where it doesn't, the request stays on
  the organization's own, and their price is what it is quoted and held for.
- **`rpm_limit`** counts every request sent to the deployment, retries
  included, for all the models of its route together. Past it the next
  deployment serves. The replicas share the count over Redis
  ([scaling.md](scaling.md)).
- **The generation** keeps the model that was asked for as its `model`, and the
  deployment's provider as its `provider`.
- **A route that can't work** is refused by `PUT /v1/admin/routes` with a 400
  `invalid_routes` that says why, and named in a warning when litegen starts: a
  pattern no model has (an id starts with its provider), or a deployment whose
  provider doesn't have the model.

## Server limits (set at startup)

These are read from `litegen.yaml` or `LITEGEN__…` variables at startup only;
they are not gateway settings and have no database row.

| what | setting | default | range |
|---|---|---|---|
| requests that run at once | `backpressure.max_in_flight` | 64 | 1–1000000 |
| memory that requests may hold together, in MB of 1,000,000 bytes | `backpressure.memory_mb` | by the machine ([Memory](#memory)) | 100–1000000 |
| a connection's time to send a request's headers, and the longest a keep-alive connection may sit idle | `server.header_read_timeout_secs` | 130 | 1–3600 |
| a request body's time to arrive, whole (a file sent to the converter has 120 s) | `server.request_body_timeout_secs` | 300 | 1–3600 |
| what a stop (SIGTERM, ctrl-c) gives open requests and the poller's current rows | `server.shutdown_grace_secs` | the vendor timeout + 30 s (150 by default; may pass 3600 when the vendor timeout is raised) | 1–3600 |
| how long a stop goes on serving, with `/health/ready` answering 503, before it begins | `server.drain_delay_secs` | 0 | 0–3600 |
| whether a Draco-compressed glTF mesh (`KHR_draco_mesh_compression`) is read at all | `mesh.draco.enabled` | `true` | `true` or `false` |
| points one Draco primitive may declare or decode | `mesh.draco.max_points` | 4000000 | 1–4000000 |
| faces (triangles) one Draco primitive may declare or decode | `mesh.draco.max_faces` | 4000000 | 1–4000000 |
| decoded attribute data one Draco primitive may hold, in MB of 1,000,000 bytes | `mesh.draco.max_decoded_mb` | 24, and less below 8 GB of memory ([Memory](#memory)) | 1–192 |
| faces per point one Draco primitive's header may declare | `mesh.draco.max_faces_per_point` | 5 | 1–64 |

- **A body arrives before it takes a slot.** A request's body is read first,
  each byte counted as it arrives against the memory there is for bodies
  ([Memory](#memory)); only a body that is all there takes one of the
  `max_in_flight` slots. A client sending slowly holds the bytes it sent, never
  a slot, and a request that waits for its vendor holds a slot and little
  memory. Two readers have a budget of their own, so no body is counted twice:
  the hook layers (with hooks, a hooked request's body is counted there, not
  again behind them), and MCP (`/mcp`, `/admin/mcp`), so the request a tool call
  sends on through the API is counted once, in the API's budget.
- **What a request names counts too.** An upload, a stored generation or a URL
  that litegen reads is held in memory, in the form its vendor takes, until the
  request ends. It counts against the same budget, once for every reference that
  names it, and so do the copies its vendor is sent: a picture, a clip or a mesh
  that travels as text is held two or three times over. One request may name
  files of half the budget, and is refused past that: `422 source_too_large`,
  whose message says how much it may name. (One file is always taken whole.) All
  files together take three quarters at the most, so nobody's files keep out
  somebody's prompt.
- **A request that waits for a file takes no slot.** A file has half a minute to
  come, from a store or a URL, and a second more for each MiB such a file may
  have; all the images a request names have a minute and a half together, and the
  image and mask of a partial edit, where a vendor takes them by link, as long
  again. Meanwhile another request has its place, so a bucket or a web server
  that sends slowly keeps nobody else's requests out. Once its files are there it
  takes the next place that comes free within ten seconds, or answers
  `503 server_at_capacity`; nothing has been paid for by then. A quote that has to
  read a clip for its price counts among its caller's `max_parallel_requests`.
- **Nor does one whose images are being kept.** A bucket has half a minute to take
  a request's images, and a second more for each MiB. Any that isn't there by then
  is in the answer itself.
- **MCP has a budget of its own,** for its messages and for the files it reads
  itself: the image `segment_image` names, the mesh `convert_3d_model` fetches, a
  preview, an asset. (What `generate_image` and its like name is read by the API
  behind them.) An answer stays in it until the agent has read it, and has two
  minutes for that, with a second more for each MiB.
- **The budget is everybody's.** litegen doesn't share it out between
  organizations: a few large requests of one can take the room for files, or
  all the slots, for as long as they run. What to do then is in the
  [RUNBOOK](RUNBOOK.md#everybody-gets-503-server_at_capacity).
- **Answers wait for their readers in rooms of their own.** A long list, or an
  image inline, lies in memory until its caller has read it, and its request is
  over by then. One whose caller takes nothing for two minutes is cut off.
  - What can be asked for again (a list, or an answer sent again for its
    `Idempotency-Key`) has one room. When there is none left for another, those of
    whoever has more there make way for it, and those read at less than 64 KiB a
    second, ten seconds aside, of whoever has as much. When too few do, all of them
    stay, and the new one is `503 server_at_capacity`: a flood of lists keeps out
    its own, and nobody else's.
  - The answer of a generation, or of a change, has three times that room beside
    it, and is always sent: no list waits for somebody's images, and no image
    makes way for a list. Only past that does whoever has the most there lose the
    one that is read the slowest.
  - Files that litegen kept don't count: they are read from the store as they are
    sent.
- **Lists are made a few at a time.** While litegen makes one, of models, keys,
  generations or logs, all of it is in memory. So it makes four at once, and on
  a hosted gateway two at once for one organization. The next waits for its
  turn, half a minute at most, and is `503 server_at_capacity` after that.
  - What a list waits for is the database. Where its rows have links that the
    app's own bucket signs, it also waits for AWS to hand out the bucket's role,
    two seconds at most: litegen signs the links itself after that.
  - Nothing that waits for a vendor or sends a file takes a turn, nor what is
    short, such as the statistics. Two answers that are no lists take one, for
    they may be as large: `GET /v1/logs/{id}/artifact`, which may have a whole
    picture in it, and one webhook delivery with all that was sent.
  - A CSV export has a turn only until it begins: it is read from the database
    and sent 250 rows at a time.
  - What a row of a list may bring has an end too
    ([lists](management-api.md#lists)).
  - `GET /v1/auth/me` has turns of its own: one person is answered twice at a
    time, and nobody waits for anybody else.
- **What a client sees.** With every slot taken, or the body budget spent:
  `503 server_at_capacity` with `Retry-After: 1`. With every slot taken the
  503 comes at once, before the body is read, on the hooked routes too; only
  a request with an `Idempotency-Key` is read first, since its body is
  hashed to recognise a repeat. A body slower than its deadline:
  `408 body_timeout` (at the default, a 25 MiB body needs about 87 KB/s). A
  body over 25 MiB, declared or sent: `413 body_too_large`; `GET /v1/models`
  serves that limit on every model as `capabilities.max_request_bytes`, so a
  client sizes its inline uploads from it. The routes that make nothing (keys,
  limits, members, organizations) take 128 KiB, which holds a list of some 2,000
  model ids, and the sign-in routes 16 KiB. What an operator sends whole has 2
  MiB: the gateway's settings, its model routes, a model's row and a provider's
  keys. JSON of more than 50,000 values (a
  real request has some tens): `413 too_many_values`, since each takes far more
  memory than its text; on `/mcp` and `/admin/mcp` it comes as a JSON-RPC error.
  A text longer than its field may be (256 characters for a name):
  `400 param_too_long`, naming the field
  ([every text has a length](management-api.md#every-text-has-a-length)).
  A string with the character U+0000, which Postgres can't store:
  `400 nul_character`, naming the field, on every route that takes JSON. A body
  that breaks off: `400 body_unreadable`. Headers slower than their deadline, or a
  connection that sends nothing: the connection is closed. One exception: a
  client speaking HTTP/2 without TLS (h2c) has no header or idle deadline
  once its connection preface is in (a stop still closes it). Behind a reverse
  proxy that talks HTTP/1.1 to litegen, as the shipped Caddyfile does, this
  does not arise.
- **An image has at most 67 megapixels** (8192 × 8192) where litegen has to
  decode it: a partial edit's image and mask, and a segmentation's image. Below
  4 GB of memory it may have fewer ([Memory](#memory)). More is refused from
  the file's header (`400 image_too_large`, or `image_unreadable` on a
  segmentation), before memory is taken for it, and the message says how many
  it may have.
- **Behind a reverse proxy,** keep the proxy's upstream idle timeout below
  `server.header_read_timeout_secs`, so the proxy always closes an idle
  connection first; otherwise it may send a request on a connection litegen
  is closing and answer 502. Caddy's default is 120 s, nginx's and AWS ALB's
  60 s, all below the default 130. Some proxies keep idle upstream
  connections much longer: Google Cloud's external Application Load Balancer
  600 s, and Envoy and Istio an hour by default. Behind those, raise
  `server.header_read_timeout_secs` above the proxy's timeout, or lower the
  proxy's.
- **A stop** ends within the grace: idle connections close at once, requests
  in progress and the poller's current rows get the grace, and whatever is
  still open at its end is cut ([RUNBOOK.md](RUNBOOK.md#graceful-shutdown-not-happening)).
  Give the orchestrator the grace + 15 s (Compose `stop_grace_period`,
  Kubernetes `terminationGracePeriodSeconds`), or lower the grace to fit.
  Behind a load balancer, set `server.drain_delay_secs` too, and add it to that
  ([scaling.md](scaling.md)).
- **`server.request_timeout_seconds` is retired.** It never limited anything;
  litegen now names it in a startup warning. A whole request has no limit: a
  vendor call has the vendor timeout, and headers, bodies and shutdown have
  the settings above.
- **Draco-compressed meshes** (`mesh.draco`, or `LITEGEN__MESH__DRACO__ENABLED`,
  `LITEGEN__MESH__DRACO__MAX_POINTS` and so on). They apply wherever litegen
  reads a 3D file: the converter (`POST /v1/utils/models3d/convert`), a 3D
  generation's delivery, and the source mesh a 3D operation (rig, animate,
  texture and the rest) works on, sent as a URL, as base64 or as a
  generation id. A Draco file's size says nothing about what it decodes to,
  so the limits are absolute, per primitive. Each primitive's header states
  its point and face counts first, and litegen checks them, and the faces per
  point, before it decodes anything.
  - **A refusal names what to change.** A primitive past a limit, or any Draco
    primitive while `mesh.draco.enabled` is `false`, is refused, and the
    message names the limit or the setting. The converter answers `422
    mesh_unsupported`. An operation's source is refused with `422
    source_format_unsupported`, before anything is billed. A generation fails
    its delivery, after the vendor has done (and billed) the work.
  - **The defaults fit real meshes.** A closed mesh has about 2 faces per
    point, and every Draco file in litegen's tests has at most 1.96. A
    double-sided mesh that shares its vertices has about 4, so the default of
    5 passes it too; a lower limit would refuse such a vendor file only after
    the vendor has billed for it. The other defaults are the limits every
    read had before they were settings.
  - **Memory.** The decoder's memory grows with points and with faces, for
    each attribute. At 24 MB and about 2 faces per point, the worst decode
    measured took 1.5 GB; at 48 MB it took 3 GB. Each face per point past 2
    adds about 0.5 GB by the same measurements, an estimate no test measured,
    so the default of 5 holds a decode to about 3 GB. On a machine with less
    than 8 GB a primitive may decode to less than 24 MB, so that a decode takes
    two fifths of the memory at most ([Memory](#memory)). Hosted deployments that
    accept uploads from untrusted users can lower it to 3 (about 2 GB worst
    case, extrapolated) at the cost of double-sided meshes. Raising
    `max_faces_per_point` raises the worst case: 16 could reach about 9 GB.

## Memory

litegen fits itself to the memory it may use. On Linux that is the limit of its
container or control group, or what the machine has if that is less. On other
systems it can't tell, and takes the limits of a large machine. Its log says at
each start, in a line that begins with `memory:`, how much it found and what it
made of it. It looks once: give a running container more, and litegen has to
start again.

**What requests hold** together is `backpressure.memory_mb`
(`LITEGEN__BACKPRESSURE__MEMORY_MB`): the bodies of requests, the files they name
and the copies their vendors are sent of pictures, MCP's messages and files, the
bodies hooks are shown, and lists nobody has read yet. A picture that travels as
text is held four times while its vendor's request is written, so a body of 25 MiB
may take 100 MiB.
Unset, it is a quarter of the memory litegen may use, and never more than
`max_in_flight` requests can bring: 141 MiB each, or 241 MiB with hooks. A
number you set is taken as it is.

| Memory litegen may use | What requests hold together | of it, the API | MCP | lists not read yet |
|---|---|---|---|---|
| 1 GB | 250 MB | 177 MB | 28 MB | 44 MB |
| 2 GB | 500 MB | 355 MB | 57 MB | 89 MB |
| 4 GB | 1000 MB | 709 MB | 113 MB | 177 MB |
| 8 GB | 2000 MB | 1418 MB | 227 MB | 355 MB |
| 16 GB | 4000 MB | 2837 MB | 454 MB | 709 MB |
| 38 GB and more | 9462 MB | 6711 MB | 1074 MB | 1678 MB |

The parts are always in these proportions. The answers of generations that nobody
has read yet may take three times the last column beside all of it. Hooks take as
much as the API, and leave less for the others; a deployment without MCP
(`mcp.enabled: false`) has its part for the rest. Each part holds one whole body
at least (25 MiB, MCP 16 MiB), however small the machine is.

**How many requests run at once** is another thing, `max_in_flight`, and does
not follow the memory: most requests only wait for their vendor.

**Work on pictures and 3D files** takes much memory for a moment: a partial edit
or a segmentation up to 24 bytes for each pixel (100 MB for a picture of 4
megapixels), and reading and converting a 3D file as a rule up to 13 times its
size. All such work together has half the memory litegen may use. What doesn't fit
beside the work that runs waits for it, a few seconds as a rule. So on a small
machine fewer 3D files are converted at once, and the largest picture and the
largest 3D file that anybody may send are smaller:

| Memory litegen may use | for this work | 3D files of 10 MB that fit at once | the largest picture | the largest 3D file |
|---|---|---|---|---|
| 1 GB | 500 MB | 2 | 20 megapixels | 38 MB |
| 2 GB | 1 GB | 5 | 41 megapixels | 76 MB |
| 4 GB and more | 2 GB and more | 10 and more | 67 megapixels | 128 MiB |

A larger picture is refused: `400 image_too_large` for a partial edit,
`400 image_unreadable` for a segmentation. So is a larger 3D file:
`413 body_too_large` by the converter, `422 source_too_large` as the source mesh of
a 3D operation. `GET /v1/utils/models3d/formats` says how large one may be, as
`max_input_bytes`.

A 3D file has 64 MiB and 13 times its size to begin with. What it takes is a
matter of what is in it as well: a few MB can hold a hundred thousand parts, or a
texture that takes hundreds of MB as pixels. litegen counts that while it reads
the file, and before it writes one. A file that takes more than it has is begun
again with more, and one that takes more than there is for all such work is
refused: `422 mesh_unsupported` by the converter, `422 source_too_large` as a
source mesh. The message says how much it takes, and how much there is.

What a vendor made is worked on up to 67 megapixels and 128 MiB on every machine,
whatever that takes: it has been paid for. Where it is more than there is for such
work, it runs alone. (The picture of a segmentation comes inside its request, so
it counts as one that somebody sent.)

There are never more at once than cores, from two to eight of each kind. With all
of the converter's places (`POST /v1/utils/models3d/convert`) taken, or after 20
seconds without memory for a conversion, the answer is `503 server_at_capacity`,
and so it is for the source mesh of a 3D operation. A generation's finished 3D
files wait as long as it takes.

**A converted file** stays in memory until it has been downloaded, for two minutes
and a second for each MiB at most, while the next one is converted. It has its
room before it is converted, as much as was uploaded, so where slow downloads
leave none the answer is `503 server_at_capacity` at once. A file that turns out
larger than its upload, and finds no room for the rest, gets that answer once it is
made, with `Retry-After: 30`: each try takes the whole conversion. All of them together
may take a sixteenth of the memory litegen may use (125 MB at 2 GB), and
so may the files on their way into the converter, but never more than 128 MiB for
each place it has.

**A Draco-compressed mesh** can be a few kilobytes and take gigabytes to read.
Unless you set `mesh.draco.max_decoded_mb`, one part of a mesh (a primitive) may
decode to about 3 MB for each GB of memory litegen may use, and 24 MB from 8 GB
up:

| Memory litegen may use | a primitive may decode to | such as |
|---|---|---|
| 1 GB | 3 MB | 62,500 points |
| 2 GB | 6 MB | 125,000 points |
| 4 GB | 12 MB | 250,000 points |
| 8 GB and more | 24 MB | 500,000 points |

The points are of a mesh with normals, texture coordinates and tangents; without
tangents there may be half as many more. A closed mesh has two triangles for
each point, so at 2 GB a model of 250,000 triangles in one piece still reads.
One that is larger is refused, and the message names the limit. Meshes that
aren't compressed with Draco have no such limit.

**A SQLite database's pages** that were read last stay in memory, so that a report doesn't read them from the disk again and
again: up to 16 MB for each of eleven connections, and less where that would be more than a sixteenth of the memory litegen may
use (below 3 GB). A query that sorts takes as much again while it runs. A connection that nobody has needed for ten minutes
gives its part back.

## Several replicas

A change saved through the admin API reaches every replica, for all five
kinds of change: gateway settings, model routes, runtime models, disabled
models and provider configs.

- **Without Redis,** every replica reloads all five from the database every 15
  seconds and applies what differs. A change reaches the others within 15
  seconds.
- **With Redis** (see [scaling.md](scaling.md)), the replica that saved the
  change also tells the others, and they reload at once: within about a
  second. The 15-second reload still runs, so a replica that was
  disconnected, or missed the message, catches up at its next one.
- The replica that saved a change applies it at once. If the database can't
  be read, a replica keeps what it has. If Redis can't be reached, saving
  still works and the others catch up within 15 seconds.

## On the dashboard

Gateway → Settings has these parts, and says in each what is in force. A blank
field follows `litegen.yaml`. What one organization may use is set under
Gateway → Organizations.
- **Prices and alerts:** the markup, and the alert webhook with a button that
  sends a test alert there ([management-api.md](management-api.md#alerts)). Every price
  on the pages has the markup in it, as a quote and the bill do; to whoever runs the
  gateway, a model's panel and Gateway → Models name the vendor's own beside it.
- **Default budgets** of organizations and end users. Each brings its window with
  it: blank beside an amount, it never starts again.
- **Stored files:** who can open what litegen keeps, where the app doesn't say
  ([storage-access.md](storage-access.md)).
- **Cache:** on or off, how long answers are kept, the size, how many are
  cached now, and "Clear cache".
- **Retries and timeouts:** the number of retries, the first and longest
  backoff, and the vendor timeout.
- **Circuit breaker:** the failures that open it, and for how long.
- **Provider keys at rest:** whether the header values and URLs of stored
  provider configs are encrypted ([provider-config.md](provider-config.md)).
