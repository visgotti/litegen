# Troubleshooting LiteGen MCP

Each entry: what you see, why, and what to do.

## Connecting

**401 Unauthorized, or the client says it needs authentication.**
The request had no usable credentials.
- Check the header is exactly `Authorization: Bearer sk_live_…`.
- Check the environment variable reached the client. Claude Code sends a
  literal `${LITEGEN_API_KEY}` when the variable is unset; Codex reads the
  variable named in `bearer_token_env_var` from its own environment, so an
  IDE launched from the dock may not see a variable exported in your shell.
- The key may be revoked, expired or blocked. Check the **API keys** page.
- With no header at all, a client that supports OAuth offers to sign in
  instead; see [OAuth](#oauth).

**402 with `quota_exceeded` from a generation.** The key's lifetime quota is
spent, or what is left doesn't cover the price. The key still connects, reads
its jobs and files, and cancels. A quota never starts again: raise or remove it on
the **API keys** page, or for so much a month set the key a budget in its place.

**403 "Host header is not allowed".** Your reverse proxy sends a `Host`
LiteGen does not know. Pass the original `Host` through, set
`server.public_base_url` to the public URL, or add the host to
`mcp.allowed_hosts`. See [self-hosting](self-hosting.md).

**403 `forbidden_origin`.** A browser-based client sent an `Origin` that is
not in the CORS origins, `public_base_url` or `mcp.allowed_origins`.

**406 Not Acceptable.** The client sent `Accept: application/json` alone.
The Streamable HTTP transport requires `Accept: application/json,
text/event-stream`. Every mainstream client sends both; a hand-written
client must too.

**400 `unknown_toolset`.** A name in `?toolsets=` is not one of the
endpoint's toolsets. The error lists the valid names.

**400 `unknown_field`.** The address asks with another name than `toolsets`
(`?toolset=`, say), which would have given the agent every tool.

**400 on every request from an old client.** The client sent an
`MCP-Protocol-Version` LiteGen does not support. LiteGen supports
2024-11-05 through 2026-07-28; update the client.

**404 on `/mcp` or `/admin/mcp`.** The endpoint is turned off (`mcp.enabled`
or `mcp.admin_enabled`), or the URL is missing the `/api` prefix your
deployment serves the API under.

## OAuth

**The client never offers to sign in, or says the server has no OAuth.** It
found no discovery documents.
- On a self-hosted server behind a path prefix, route the root
  `/.well-known/oauth-*` to LiteGen; see [self-hosting](self-hosting.md#oauth).
  `curl https://app.example.com/.well-known/oauth-protected-resource/api/mcp`
  should print JSON.
- `mcp.oauth.enabled` is `false`: the 401 then says only
  `Bearer realm="litegen"`.

**The client says the issuer or the resource doesn't match.**
`server.public_base_url` is not the address the client connected to. Set it
to the public HTTPS URL, prefix included (`https://app.example.com/api`).

**"Can't sign in to LiteGen: This app's sign-in link is invalid".** LiteGen
could not trust the request enough to send you back to the app: it doesn't
know the client, the client's metadata document could not be fetched, the
redirect URI is not one the client declared, or the link gives the client
or the redirect URI twice. Connect again from the app. If it repeats, remove
LiteGen from the app and add it again, so the app registers afresh: LiteGen
deletes a registration never used within 30 days, or unused for a year with
no sign-in left. A self-hosted server must be able to reach the client's
metadata URL over HTTPS (on `claude.ai` or `chatgpt.com`, for example).

**"Can't sign in to LiteGen: This app's sign-in request has a problem".**
The app's sign-in link is wrong in a way only the app can fix: the page names
the problem (no PKCE, a `response_type` other than `code`, `ai:` and `admin:`
scopes at once, or a `resource` that isn't one of LiteGen's MCP endpoints) and
the app's host. LiteGen shows this page instead of sending you back, because
it doesn't trust that host to receive the error before you've signed in. The
link on the page hands the app the error if you want it to. An operator can
list hosts in `mcp.oauth.trusted_redirect_hosts` to send their errors straight
back ([self-hosting](self-hosting.md)); apps on `localhost` always get them.

**"Too many sign-in attempts came from your network", or a 429 from
`/oauth/register`.** Each address may start 30 sign-ins a minute
(`mcp.oauth.rate_limit_per_minute`). Wait the seconds the page or the
`Retry-After` header gives, then connect again. On a self-hosted server
where this happens to everyone at once, the proxy is probably not passing
visitors' addresses, so they all share its allowance; see
[self-hosting](self-hosting.md#behind-a-reverse-proxy). With several replicas
and Redis set, the allowance is shared across them, so a retry on another
replica doesn't help. With `LITEGEN_FAIL_CLOSED_RATE_LIMIT_ENFORCEMENT` on, a
503 from `/oauth/register` or `/oauth/authorize` means the replica can't reach
Redis to count the request: wait a moment and connect again.

**"This sign-in request has expired. Go back to the app and connect
again."** A sign-in must be answered within ten minutes, and only once.
Start it again from the app.

**"Your role in your organizations can't grant what this app asks for."**
The app asked only for scopes your role can't approve, such as `admin:write`
as a member. Ask an owner or admin to connect it, or have the app ask for
`admin:read`.

**The app reports `access_denied`.** Someone chose **Deny** on the sign-in
page. Connect again to approve.

**The app reports `invalid_target`** (or LiteGen's page names it). It asked
to sign in for a `resource` that is not one of LiteGen's MCP endpoints,
usually because `server.public_base_url` differs from the URL the app uses.

**The app reports `invalid_scope`** (or LiteGen's page names it). It asked for `ai:` and `admin:` scopes
at once (one sign-in is for one endpoint: connect each endpoint on its own),
for `admin:` scopes on a server without `/admin/mcp`, or, when refreshing,
for more than you approved.

**The app reports `invalid_client`.** The message says why:
- "LiteGen has no client with this client_id": the app's registration was
  deleted (see above). Remove LiteGen from the app and add it again.
- A message about the client assertion: the app signs its requests
  (`private_key_jwt`, as ChatGPT does), and LiteGen could not check the
  signature. The app's clock may be more than a minute off, or its keys
  moved. A self-hosted server must be able to fetch the app's `jwks_uri`
  over HTTPS (`https://chatgpt.com/oauth/jwks.json` for ChatGPT).

**The app reports `unauthorized_client` when refreshing.** It registered
without the `refresh_token` grant, so LiteGen gives it no refresh tokens. It
signs in again when its access token expires, every hour.

**401 `invalid_token` after signing in.** LiteGen no longer accepts the
access token. The client should refresh it or sign in again; the message
says why:
- "the access token is unknown, expired or revoked": access tokens last an
  hour, and clients refresh them on their own. When the refresh fails too,
  the sign-in itself has ended; see the next entry.
- "this sign-in is for the other MCP endpoint": a `/mcp` sign-in was used on
  `/admin/mcp`, or the other way round. Sign in to each endpoint.
- "the person who approved this app can no longer act in its organization":
  you left the organization, or your account was deactivated.
- "the app this sign-in was approved for no longer exists": the app picked on
  the sign-in page was deleted. Sign in again and pick another.

**The client keeps asking to sign in again (`invalid_grant` on refresh).**
The refresh token stopped working. The message says why:
- "the app's access was revoked": someone revoked it under **Connected
  apps**, or the app revoked it itself.
- "the person who approved this app can no longer use LiteGen there": you
  left the organization, or your account was deactivated.
- "the app this sign-in was approved for no longer exists": the app picked on
  the sign-in page was deleted. Sign in again and pick another.
- "the refresh token is expired or revoked": refresh tokens last 30 days by
  default.
- "the refresh token was used before; the app's access is revoked": a
  refresh token was used twice, so LiteGen ended the sign-in in case the
  token was stolen.

**Signed in, but a tool is missing.** The scopes you approved don't open it
(`ai:read` alone can't generate, `admin:read` can't change anything), or
your role can't use it. Sign in again and approve other scopes; see
[permissions](permissions.md#oauth).

## Tools

**A tool I expected is missing.**
- The key lacks the scope. An AI key (`generate`) has no management tools;
  `read` and `admin` add them. See [permissions](permissions.md).
- It's on the other endpoint: generation is on `/mcp`, management on
  `/admin/mcp`.
- `?toolsets=` in the URL leaves it out.
- Organization, app and member tools need a signed-in user, never a key.
- Signed in with OAuth: the scopes you approved leave it out (see
  [OAuth](#oauth)).
- The hosted master key belongs to no organization, so on `/mcp` it sees
  only the model catalog.
- The client lists only a subset (Claude Code's tool search loads tools on
  demand; some clients cap the count). Use toolsets to narrow the list.

**`Unknown tool: …`.** The credential cannot call that tool (as above), or
the name is misspelled.

**`HTTP 4xx …` tool errors.** These are LiteGen's own answers: the same
status, code and message the HTTP API gives. Common ones:
- `budget_exceeded` (402): a budget on the key, org, app, member or end user
  is spent, or what the gateway lets your organization spend on its vendor
  keys. `get_my_limits` shows which, with your key's own quota and rate.
- `model_not_allowed` (403): the org, the app or a limit on your key restricts
  models. `list_models` shows the ones you can use.
- `provider_not_configured` (400): the gateway has no key for that model's
  provider, or the key lacks a setting the model needs beside it, which the
  message names. `list_models` leaves such models out.
- `param_enum_mismatch`, `param_out_of_range` and the other `param_…` codes
  (400): a parameter is wrong. The message says what the model takes, and
  `get_model` shows all of it. [Every code](../errors.md).
- `request_unsupported` (400): the model can't make this combination (for
  example MiniMax Hailuo at 10 s and 1080P). Nothing was sent to the vendor or
  billed; change the request.
- `rate_limit_exceeded` (429): the key's per-minute limit. Each tool call
  counts as one request, however much LiteGen reads to answer it, but for those
  that ask how a job is doing (`wait_for_generation`, `get_generation`, `get_video_status`,
  `get_3d_model_status`): a key may ask that ten times as often.
  `wait_for_generation` takes half of that at most, and sits out a 429 instead
  of failing.

**`list_generations` shows no failure, and `generation_not_found` (404) for an id
from an error.** A generation is what a vendor took or made. A request that its
vendor refused, or that failed at once, made none: it is in the request log, with
the reason. Ask `list_request_logs` or `get_request_log` on `/admin/mcp`, with a key
that has the `read` scope. One that LiteGen refused itself, for a parameter or a
limit, is in neither: only its answer said why.

**An upload is refused.** `upload_unsupported_image`: models take PNG, JPEG,
WebP or GIF, and a phone's photo is often a HEIC. The answer has the command
that converts it, and the same link takes the result. `upload_is_form`: the
file went as a form (`curl -F`); send it as it is, with `curl -T`. `upload_link_expired`:
the link works for 15 minutes; `create_upload` makes another. A connection
refused: the link starts with `server.public_base_url`, which the agent's
machine must be able to reach ([uploads](../uploads.md)).

**`list_models` comes back empty.** Nothing you may use has its provider set
up, its key lacks what the model needs beside it (`needs_setting`, such as a
bucket), or your limits allow nothing of that `media_type`. `all: true` lists
every model, with `is_available` saying which you can use. On your own gateway,
set one up on `/admin/mcp` with `import_provider_keys`
([importing keys](../provider-config.md#importing-keys-from-a-file)).

**`import_provider_keys` answers `key_import_disabled` or
`key_file_not_allowed`.** LiteGen reads only files listed in its
`provider_key_files` setting, on its own server. Add the file or its directory
there and restart. A path on your machine doesn't count when LiteGen runs
elsewhere, a container included.

**"… replaces all of … Left out, and so cleared: …".** The tool replaces
everything that is stored there, and the call didn't mention something that is
set. Nothing was changed. Send what the message names to keep it, or `null` to
clear it. To change one setting of a provider, `update_gateway_provider` keeps
the rest by itself.

**"LiteGen ignored these parameters".** The call used `strict: false` and
the model doesn't take those parameters. Drop them, or check `get_model`.

**Results end with `_truncated`.** The full result was over 100,000
characters. Use the tool's paging or filter arguments; for models, filter
`list_models` by `media_type` and read one with `get_model`.

## Long jobs

**The client times out during image generation.** Some image models take a
minute or more, and clients default to short limits: Claude Code allows 60 s
per HTTP request, Codex 60 s per tool call, and OpenAI's Agents SDK only 5 s
per session request. Where the model's vendor works in jobs, `generate_image`
answers after 45 s (`timeout_seconds`) with a job id for `wait_for_generation`.
A vendor that answers with the image itself is waited for: raise the limit for
those (each client page shows how) to at least 600 s. The image a client gave
up on is made and billed all the same: `list_generations` finds it, and the
same call with the same `idempotency_key` returns it once it is made.

**`wait_for_generation` keeps returning "Still processing".** It waits at
most `timeout_seconds` (default 45, max 230) so it fits client limits. Call
it again with the same id; the job keeps running on LiteGen in between. It
reads the job's state at once, then again after two seconds, and the gap
grows to ten.

**No progress updates.** Progress needs a client that sends a progress token
and a proxy that does not buffer `text/event-stream` responses. See
[self-hosting](self-hosting.md).

## Files

**A link answers 401.** The app keeps its files [private](../storage-access.md):
a link opens only with a LiteGen key that may read the file, and the result says
so. `get_generation_asset` hands the file over, up to 8 MiB. For links that anybody
can open for a while, an owner or admin sets the app's access to `signed`.

**A link answers 404, or a generation has none.** Its files were deleted: on
request, or because the time to keep them was over ([how long that
is](../storage-access.md#retention-and-deleting)). `files_deleted_at` in
`get_generation` says when, and `files_deleted_reason` why. While they are there,
`files_kept_until` says how long they stay.

**No image preview appears.** Previews are on by default for
`generate_image`; check the call didn't pass `preview: false`. A preview is
skipped (never an error) when the image can't be fetched or decoded. The
full image is always at its URL.

**A preview shows a grey checkerboard.** It stands for what is transparent in
the picture, which a JPEG can't show. The file itself has no checkerboard.

**"The converted file is over MCP's 8 MiB limit".** Call
`POST {public_base_url}/v1/utils/models3d/convert` directly for large meshes.
