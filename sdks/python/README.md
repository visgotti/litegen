# litegen-sdk — Python SDK for LiteGen

First-party Python SDK for **[LiteGen](https://litegen.ai)** — one API for every AI image, video & 3D generation model.

## Install

The package isn't on PyPI yet. Until it is, take it from the repository:

```bash
pip install "litegen-sdk @ git+https://github.com/visgotti/litegen#subdirectory=sdks/python"
```

It is called `litegen-sdk` and imported as `litegen`. The package called `litegen` on PyPI is somebody else's. It runs on Python 3.10 and later.

## Quick start

```python
from litegen import LiteGenClient

client = LiteGenClient(
    base_url="http://localhost:4000",  # your LiteGen; LITEGEN_BASE_URL when left out
    api_key="sk_live_...",             # a key of yours; LITEGEN_API_KEY when left out
)

# An image: the answer holds it.
image = client.images.generate(
    model="openai/gpt-image-2.6-flare",
    prompt="a serene mountain landscape at sunset",
)
print(image["data"][0].get("url"))

# A video is a job. Wait for the finished clip...
video = client.videos.generate(
    model="runway/gen4.5",
    prompt="a timelapse of a city skyline at dusk",
).result()
print(video["status"], video.get("video_url") or video.get("error"))

# ...or go through it to see how far it is.
for update in client.videos.generate(model="runway/gen4.5", prompt="..."):
    print(update["status"], update["progress"])
```

A job is sent when you first use it: the call alone, with neither `.result()` nor a loop, starts nothing. To start one and leave it, take its `.id` (see [Webhooks](#webhooks)).

`client.models.list(available=True)` lists the models that work on your LiteGen, and `client.images.estimate_cost(...)` prices a request without running it.

`AsyncLiteGenClient` has the same methods, awaited: `await client.images.generate(...)`, `await client.videos.generate(...)`, `async for update in client.videos.generate(...)`. See [`examples/`](./examples) for programs to run.

## What comes next

**Save the file.** Your LiteGen key is enough, also where the links are private:

```python
from pathlib import Path

image = client.images.generate(model="openai/gpt-image-2.6-flare", prompt="a red panda")
Path("panda.png").write_bytes(client.generations.download_asset(image["id"], 0))
```

**Edit a picture of your own.** Send it first, then name it as the `init` image:

```python
photo = client.uploads.send("photo.png")
edited = client.images.generate(
    model="openai/gpt-image-2.6-flare",
    prompt="make it night",
    reference_images=[{"type": "upload", "value": photo["id"], "role": "init"}],
)
```

A picture that LiteGen made is named by its id, `{"type": "generation", "value": image["id"], "role": "init"}`, and not by its link, which on your own computer nobody else can open.

**Say which of your customers it is for.** Their budget, block and spend count only the requests that name them. Setting a customer up, and reading what each has spent, takes a key with the `admin` scope, or the master key; your app's own key makes the pictures:

```python
import os

admin = LiteGenClient(api_key=os.environ["LITEGEN_ADMIN_KEY"])
admin.end_users.create("customer-42", limits={"max_budget_usd": 5, "budget_duration": "30d"})

client.images.generate(
    model="openai/gpt-image-2.6-flare",
    prompt="a birthday card",
    end_user="customer-42",
    tags=["cards"],
)  # 402 budget_exceeded once the $5 of these 30 days are spent
spend = admin.spend.report(group_by="end_user")
```

**Try again when it fails for the moment.** A rate limit, a full server, a deploy that cuts the connection:

```python
steady = LiteGenClient(max_retries=4)
```

Reads are sent again by themselves, twice at most. With `max_retries`, so is what costs money: the client gives all tries of a request one `Idempotency-Key`, so it is made and billed once, and a try cut off in the middle is answered with what the server made of it. It waits as long as the server's `Retry-After` says. A key you make yourself (`idempotency_key=`) does the same across a restart of your program.

**Don't wait for a slow image.** Some vendors run images as jobs. Take the id, and come back for the picture:

```python
answer = client.images.submit(model="bfl/flux-pro-1.1", prompt="a lighthouse")
lighthouse = answer if "data" in answer else client.images.wait_for_completion(answer["id"])
print(lighthouse["data"][0].get("url"))
```

**Go through all of a list.** `list()` answers one page, `iterate()` every row, page after page:

```python
for generation in client.generations.iterate():
    print(generation["id"], generation["status"], generation["cost_usd"])
```

`logs.iterate`, `audit.iterate`, `spend.iterate_logs` and `keys.iterate_webhook_deliveries` do the same, with the filters of their lists.

**Test your app without a vendor.** Start LiteGen with an empty `LITEGEN__PROVIDERS__MOCK__API_KEY=` in its environment, and these models answer for nothing: `mock/visual-image-gen` (a picture), `mock/visual-video-gen` (a clip), `mock/mesh-3d` (a mesh), `mock/fail-3d` (a job that fails) and, with `wait=60000` in the prompt, `mock/rate-limited-image` (a 429 the first time, a picture the next).

**Types.** Answers are plain dicts, and requests plain keyword arguments. What each holds is a `TypedDict` in `litegen.types`, called as the API's document calls it (`ImageGenerationResponse`, `ModelInfo`, `EntityLimits`), so an editor completes the names and a type checker finds a misspelt one. A key that may be missing from an answer is read with `.get(…)`.

## 3D models

3D generation is always asynchronous. `generate` returns a handle: block on it with `.result()`, or iterate it to stream progress.

```python
final = client.models3d.generate(
    model="fal/hyper3d-rodin",
    prompt="a weathered bronze garden gnome",
    output_formats=["glb", "obj"],
).result()  # polls until completed, failed or cancelled; a failure is returned, not raised

if final["status"] == "completed":
    for asset in final.get("assets", []):
        if asset["kind"] == "mesh":
            print(asset["format"], asset["url"])
else:
    print(final["status"], final.get("error"))

# Stream instead of blocking; `progress` is LiteGen's unified 0-100 value.
for update in client.models3d.generate(model="fal/hyper3d-rodin", prompt="a teapot"):
    print(update["status"], update["progress"])
```

- **Image-to-3D:** pass the picture as a reference image with the `init` role. Image-only models such as `fal/trellis` and `fal/hunyuan3d-v2` take no prompt, so leave it out: `client.models3d.generate(model="fal/trellis", reference_images=[{"type": "url", "value": "https://example.com/chair.png", "role": "init"}])`. Multiview models take one image per `view-front` / `view-back` / `view-left` / `view-right` / `view-top` role.
- **`output_formats` is a promise:** a `completed` job carries a mesh asset in every format you listed, or the job fails. The server decides which formats a model can deliver (see its `output_formats` param in `client.models.get(model_id)`). Any conversion happens on the server, never in the SDK.
- **Lax mode:** with `strict=False`, what strict mode refuses (params the model doesn't take, and fields the request has no such name for, one inside an object by its path, such as `animations[0].duration`) is dropped instead, and `job.dropped_params` lists it: at most 32 names, then a last `+N more` counting the rest.
- **What a model accepts:** `client.models.get(model_id)` returns its `params` and, beside them, `litegen_params`: the fields litegen applies itself (`ground`, `center`, `height_m`), with their bounds.
- **Cancel** an in-flight job with `client.generations.cancel(job.id)`.
- **Convert** a mesh you already have: `client.models3d.convert("mesh.glb", from_format="glb", to_format="stl")`, given a path or the file's bytes, returns a dict with `content` (bytes), `content_type`, `filename`, `format` and `losses` (what the target container could not keep, e.g. `["uvs"]`). It is a standalone utility: nothing is generated or billed. `client.models3d.convert_formats()` lists the containers it handles and its size cap. Pass `package="zip"` to get a zip holding the file and whatever goes beside it (an OBJ's `.mtl` and textures); the SDK returns it unopened.
- **Pace and timeout:** a wait reads the job's state every 2 seconds at first and less often the longer the job runs, at most 10 seconds apart (`interval=` sets a pace of your own). It gives up after `JOB_DEFAULT_TIMEOUT` (2 hours 5 minutes) by default, past the 2 hours after which the server fails a job itself (override with `timeout=` in seconds), and raises `LiteGenPollingTimeoutError`. That stops the waiting, not the job, which can still complete and be billed: resume with `client.models3d.wait_for_completion(job_id)`.
- **Waiting with a read-only key:** a video or 3D job's polls (`.result()` or iterating the handle, `videos.wait_for_completion`, `videos.poll`, `models3d.wait_for_completion`, `models3d.poll`) read its status route, `GET /v1/videos/{id}` or `GET /v1/models3d/{id}`. That route takes the `generate` scope, because a status read can move the job on. A key without it gets a 403 `forbidden_scope` `LiteGenAPIError` on the first poll: a Read-only key, or any key whose owner is a Viewer. Such a key waits with `client.generations.wait_for_completion(job_id)`, which reads the job's row (`GET /v1/generations/{id}`, a `Generation`) while the server's own poller moves the job on.
- **Which models:** `client.models.list(media_type="model3d")` lists the 3D ones.

The async client mirrors this: `await client.models3d.generate(...)`, `async for update in client.models3d.generate(...)`, `await job.id()` and `await job.dropped_params()`. See [`examples/generate_3d.py`](./examples/generate_3d.py).

## Timeouts, headers and errors

- **Timeouts:** a request waits up to `DEFAULT_TIMEOUT` (690 s) unless `timeout=` says otherwise: a synchronous call can take three vendor attempts of up to 120 s each, after fetching a 3D operation's URL source for up to 300 s.
- **For one call:** `images.generate`, `submit` and `segment`, `videos.generate`, `models3d.generate` and `estimate_cost` take `request_timeout=`, `max_retries=` and `extra_headers=` of their own. On a job `timeout=` is how long to wait for it, and `request_timeout=` how long each of its requests may take.
- **Errors:** a non-2xx answer, a redirect included, raises `LiteGenAPIError` (`LiteGenValidationError` for a request refused as it stands: a 400, 404, 410 or 422 of type `validation_error`) with its `status`, `code`, `param`, `retryable`, `retry_after` and `body` (the error response's JSON, when it was JSON). `retryable` says whether the same request may work later: true for a rate limit, a server at capacity, a vendor's 5xx or a 503 `circuit_open` (the model keeps failing at its vendors, so litegen leaves them alone for a moment), false for a vendor's refusal, and `None` where the server doesn't say, as when it refuses a request before any vendor is asked (a wrong key, a wrong model, a bad value). So only `True` means that it is worth sending again. `LiteGenConnectionError` is a server that isn't there or a connection that was cut, `LiteGenTimeoutError` a request that took longer than it may, `LiteGenPollingTimeoutError` a wait that ran out. All are `LiteGenError`s, and so is an address that answers and isn't the API's, such as the dashboard's.
- **Cut off in the middle:** what is billed may be made all the same when the connection breaks or a proxy gives up first, and the error says so. Look for it with `client.logs.list()` before you send it again, or let `max_retries=` do that for you.
- **Finding a failure again:** `err.request_id` is in every line the server logged about the request, and `err.generation_id` is its row, `client.logs.get(err.generation_id)`, when it came as far as a vendor. On an image's 504 `vendor_timeout` that is the picture still to come: `client.images.wait_for_completion(err.generation_id)`.
- **Response headers:** `on_response=` is called with every `httpx.Response`, errors included; `response_meta(response.headers)` reads litegen's (`dropped_params`, `rate_limit`, `idempotent_replayed`, `retry_after`, `request_id`). A `LiteGenAPIError` carries its response's `headers`. Quotes (`estimate_cost`), `images.segment` and image generations name what lax mode dropped there, in the same header.
- **Rate limits:** a key's own `rpm_limit` counts every request made with it, except those that ask how a job is doing. They have a bound of their own, ten times as high, so waiting for jobs doesn't use up what new ones need. `client.limits.mine()` tells a key all that limits it: its own quota, what it has spent and its requests a minute (`key`), and the budgets of its organization, application and person (`data`).
- **Waiting less:** cancelling a wait (`asyncio.wait_for(job.submitted, 5)`) leaves the request running, and using the job again gets its answer. A sync submit you interrupt with Ctrl-C may have started the job, so using that handle again raises `LiteGenError` instead of submitting another.
- **Cancel** returns the row as settled (a cancelled job is refunded) with `vendor_cancelled`, whether the vendor took the cancel.
- **Metadata:** send `metadata=` (a string map, at most 1 KB) with any generation; it is echoed on every answer, and `logs.list(metadata=...)` / `stats.get(metadata=...)` split logs and spend by it. `stats.get` counts the last 30 days unless you give it `days=` (1 to 365), so pass `days=365` with the `metadata` of a project older than that; its `since` says from when it counted.
- **Health:** `client.health.live()` and `client.health.ready()` are the liveness and readiness probes (no credential needed); `ready()` answers `{"status", "checks": {"db", "providers"}}` and raises `LiteGenAPIError` with `status` 503 while the server is not ready. `client.health.check()` checks the providers set up with the gateway's own keys, so it takes the master key (or, single-tenant, the `read` scope in the deployment's org). When a provider answered unhealthy, the server answers 503 with the same report (`status` `"degraded"`), and `check()` returns it as it returns a 200's; any other error raises.

## Webhooks

Give your key a `webhook_url`, and LiteGen posts every video, 3D model and late picture there once it is done. Then you only have to start the job. Its `id` sends it, and is there as soon as LiteGen has it:

```python
job_id = client.videos.generate(model="runway/gen4.5", prompt="a timelapse of a city skyline at dusk").id
```

Without `.id` nothing is sent, and no webhook comes. With the async client it is `await client.videos.generate(...).id()`.

Anyone who learns the `webhook_url` can post to it too, so check that a webhook comes from litegen before you trust it. `verify_webhook(body, signature, api_key)` says whether litegen signed it for your key. Give it the raw request body, before anything parses it, and the `X-Litegen-Signature` header:

```python
from litegen import verify_webhook

@app.post("/litegen-webhook")
async def webhook(request: Request) -> Response:
    body = await request.body()
    if not verify_webhook(body, request.headers.get("X-Litegen-Signature"), os.environ["LITEGEN_API_KEY"]):
        return Response(status_code=401)
    generation = json.loads(body)
    ...
```

## Keys, audit log, provider configs, invitations and password resets

- **Make a key:** `client.keys.create("ci", scopes=["generate", "read"], limits={"max_budget_usd": 20, "budget_duration": "1mo"}, rpm_limit=60, webhook_url="https://…", expires_at="2027-12-31T00:00:00Z")` answers the key with its secret, `key`, shown only this once; everything but the name is optional. `client.keys.current()` tells which key the client itself acts with, and what it may do. `client.keys.rotate(key_id)` gives a key a new secret and stops the old one at once.
- **Edit a key:** `client.keys.patch(key_id, **fields)` is a JSON merge patch. A field you pass is set and one you leave out stays as it is; `None` is sent as `null`, which clears `token_quota`, `rpm_limit`, `webhook_url` (`""` clears it too) and `expires_at`. So `client.keys.patch(key_id, rpm_limit=None)` removes the key's rate limit and changes nothing else. `name`, `scopes` and `is_active` can't be cleared.
- **Webhook deliveries:** `client.keys.list_webhook_deliveries(key_id)` answers a page of the key's webhook delivery attempts, newest first, and `client.keys.iterate_webhook_deliveries(key_id)` all of them. Every attempt of one delivery has the same `delivery_id`, the `X-Litegen-Delivery-Id` header its receiver got: delivery is at least once, so a receiver drops a repeat by that id. `client.keys.redeliver_webhook_delivery(key_id, delivery_id)` sends a delivery that ended (`delivered` or `failed`) again, as a fresh series of attempts under the same id, and returns its state; it raises a 409 `delivery_pending` while the delivery is still being sent, and a 429 `redeliver_too_soon` within a minute of its last redeliver (`retry_after` says when to ask again).
- **Audit log:** `client.audit.iterate(action="key.create", from_="2026-11-01")` goes through the entries of the org you act in, and `client.audit.list` answers a page of them; the master key reads another org's with `org_id=`. An entry filed under no org (in hosted mode, the master key's changes to the gateway and to accounts) has no `org_id`, and only the master key reads those.
- **Provider configs:** `client.admin.providers.configure(name, **config)` replaces a provider's runtime config, while `client.admin.providers.patch(name, **fields)` changes only what you pass and keeps the rest: `None` clears a field so it falls back to env/YAML, a secret (`api_key`, `api_keys`, `key_id`, `key_secret`) left out or `None` keeps its stored value while `""` removes it, so the env/YAML one applies again, and a `model_mapping`, `extra_headers` or `options` you pass replaces the stored one whole. Both answer the config with its secrets masked. An `api_base` with user info comes back as `https://[redacted]@host/v1`; sent back unchanged, it keeps the URL in force. `client.admin.providers.import_keys()` copies keys from a file on the server's own disk into its database, encrypted: only a file the operator listed in `provider_key_files`, and the answer names each provider and its key's last four characters, never the key. `dry_run=True` says what it would do and stores nothing.
- **Invitations:** `client.orgs.members.invite(org_id, email="ann@example.com", role="member")` answers the invitation with its `token` and `invite_url`, shown only this once. litegen sends no email, so hand one of them to the invitee; `invite_url` is `None` when the server has no `server.public_base_url`, so build `/invite/{token}` on your dashboard's origin. `client.orgs.invitations.list(org_id)` lists the invitations still pending (without their tokens), and `client.orgs.invitations.revoke(org_id, invitation_id)` revokes one. To send a lost link again, revoke it and invite anew. These take the master key (or a signed-in person's session); an API key gets a 403 `session_required`.
- **Your account:** `client.account` acts for a person who is signed in, so give the client their session and no `api_key`: `LiteGenClient(default_headers={"Cookie": "litegen_session=…", "X-CSRF-Token": "…"})`. Beside a session the client leaves out the `LITEGEN_API_KEY` of its environment, which it otherwise sends when you pass no key. Its methods: `get()`, `patch(current_password=…, new_password=…)` (or `email=…`), `connect("github")`, `disconnect("github")`, `accept_invitation(token)`, `list_sessions()` and `revoke_session(id)`. An API key gets a 403 `session_required`: it belongs to an organization, not to somebody's sign-in.
- **Password reset links:** `client.users.password_reset_link(user_id)` issues a link that sets an account's password once within the hour, shown only in this answer: litegen sends no email, so hand the account's owner its `reset_url` (`None` when the server has no `server.public_base_url`: build `/reset-password/{token}` on your dashboard's origin) or its `token`. It takes the master key, or a signed-in person who outranks the account in every org it belongs to (never for their own account; for a deactivated account, only someone who may reactivate it, since confirming the link reactivates it); an API key gets a 403.

The async client has the same methods, awaited.

## Versions

The package follows semantic versioning, and [CHANGELOG.md](./CHANGELOG.md) lists every release; `litegen.__version__` is the version you have.

## Links

- Website: https://litegen.ai
- License: MIT
