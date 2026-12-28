# Changelog

Every release of `@litegen/sdk`. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/spec/v2.0.0.html): until 1.0.0 a
minor release may change behaviour, and says how here.

## [Unreleased]

### Added

- `endUser` and `tags` on `images.generate`, `submit` and `segment`,
  `videos.generate`, `models3d.generate` and the three `estimateCost`: which of
  your customers a request is for, in any alphabet, and labels to split spend
  by. A customer's budget, block and spend report count only what names them.
- `timeoutMs`, `headers` and `maxRetries` of one call, on the same methods. For
  a job, whose `timeoutMs` is how long to wait for it, `requestTimeoutMs` is
  how long each of its requests may take.
- `maxRetries` on the client: how often a request is sent again that failed for
  the moment (a 429, 502, 503 or 504, a connection refused or cut), after the
  server's `Retry-After`. Set, it holds for what is billed too: the client makes
  one `Idempotency-Key` for all tries of a request, so it is made and billed
  once, and a try cut off in the middle is answered with what the server made
  of it. Left out, only reads and prices are sent again (see Changed).
- `fbxEncoding: "ascii"` on `models3d.convert` writes an FBX as text, and a zip
  of a model and the files it names goes in as it is.
- `images.getStatus(id)`, `images.waitForCompletion(id)` and `images.poll(id)`:
  the picture of an `images.submit` that answered with a generation to come, or
  of a `generate` whose vendor ran out of time, in the shape `generate` answers
  (`ImageGenerationState`).
- Lists go to their end by themselves: `for await (const generation of
  client.generations.list({ per_page: 100 }))` brings every row once, page after
  page. So do `logs.list`, `audit.list`, `keys.listWebhookDeliveries` and
  `spend.logs`. Awaited, each is the page it was.
- What one is looking for, on more lists: `logs.list` and its CSV export by
  `id`, `media_type`, `key_id`, `user_id`, `end_user` and `tag`;
  `generations.list` by `status`, `media_type`, `model`, `key_id`, `user_id`,
  `end_user`, `tag`, `from` and `to`; `keys.list` by `q` (in the name, say) and `status`;
  `audit.list` by `actor` and `target_id`; `spend.report` and `spend.logs` by
  `status`; `models.list` by what a model can do (`supports`) and its `task`;
  `admin.models.list` by `provider`, `media_type`, `source` and `disabled`;
  `admin.orgLimits.listPage` by `q` (in the name, or how the id begins). The
  master key reads another organization's logs, generations and statistics with
  `org_id`.
- Whose it was, by name: `key_name`, `user_email`, `end_user` and `tags` on the
  rows of `logs.list`; `key_name`, `user_email`, `org_name`, `app_name` and
  `error` on those of `spend.logs`; `name` on each group of `spend.report`;
  `entity_name` on limits; `owner` and `last_used_at` on the keys of `keys.list`.
- `actor_user_id` on the rows of `audit.list`: the account behind an entry.
- On `health.check()`: the server's `version`; `circuits`, what is left alone for
  a while because it kept failing; and of each provider its `keys` one by one,
  whether the account has credit, and how many requests failed lately.
- `api_url` on `auth.config()`, `org_name` and `invited_by` on an invitation.
- `keys.create({ name, scopes: ["generate"], limits: { max_budget_usd: 20,
  budget_duration: "1mo" } })`: a key's scopes as a list, and its budget in the
  call that makes it.
- `keys.current()`: the key the client acts with, where it acts and what it may
  do.
- `limits.mine()`: all that limits the caller. Beside the rows of `limits.me()`
  it has the key's own quota, what it has spent and its requests a minute
  (`key`), and who allows it some models only (`models_restricted_by`). A key
  with nothing but a quota has no row, so `limits.me()` alone reads `[]`.
- `admin.providers.check(name)` and `orgs.providerCredentials.check(orgId,
  provider)`: whether the vendor takes a key that is stored.
- `admin.testAlert()`: sends a test alert to the gateway's `alert_webhook_url`,
  and answers what became of it.
- `generations.downloadThumbnail(id, index)`: a picture small, for the row of a
  list.
- `admin.orgs.suspend(orgId, { reason })` and `admin.orgs.resume(orgId)`: stop an
  organization without deleting it, and let it go on.
- `account.patch({ current_password, email })`: another address to sign in with.
- `requestId` on `LiteGenAPIError` and in `readResponseMeta`: the server's
  `X-Request-Id`, which every line it logged about the request carries. Send
  your own with `headers`.
- `generationId` on `LiteGenAPIError`: the generation a failed request made,
  whose row is `logs.get(generationId)`. On an image's `vendor_timeout`, the
  picture still to come.
- `LiteGenConnectionError`: nobody listens at the address, or the connection was
  cut. It names the address and the reason (see Changed).
- `LITEGEN_API_KEY` and `LITEGEN_BASE_URL` of the environment stand in for an
  `apiKey` and a `baseUrl` left out, as in the Python SDK. A client that acts
  for somebody signed in (`getAuthToken`, `getCsrfToken` or a `litegen_session`
  cookie) reads no key.
- A job is a promise like any other: `videos.generate(…).catch(…)` and
  `finally`, and it fits where a `Promise` is asked for.
- Every type a method takes or answers can be imported by its name:
  `AccountUser`, `ApiKeyDetail`, `RotatedKeyResponse`, `SessionInfo` and 16 more
  were missing.
- `model` on a route's deployment (`RouteDeployment`): which of the provider's
  models it runs, when that isn't the one of the same name.
- `admin.orgLimits`: what the gateway's operator lets each organization use, which
  its people see (`entity_type` `org_cap` in `limits.list` and `limits.me`) and
  can't change. Its budget counts only what runs on the gateway's own vendor
  keys. `default_org_max_budget_usd` and `default_org_budget_duration` in the
  gateway's settings hold for the ones without, and `follows_default` says so.
- `org_id` and `app_id` on what `logs.getArtifact` answers.
- `needs_setting` on a model: what its provider needs beside the key, such as the
  bucket Luma Ray 2 on Bedrock writes to. Without it the model isn't available.
- `logs.get(id)`: one request's log row.
- `audit.get(id)`: one entry of the audit log. A list leaves out what is large, a
  long prompt or all that a change found and left, and names it in the row's
  `left_out`: `audit.get`, `logs.get` and `generations.get` have it.
- `keys.getWebhookDelivery(id, attemptId)`: one attempt of a webhook delivery,
  with all that was sent and came back.
- `groupBy: "hour"` on `spend.report`, whose answer's `truncated` says when
  there were more groups than it lists.
- `status` (`active`, `blocked`, `expired` or `revoked`) and `revoked_at` on
  each key.
- `account.connect("github")`: where to send the browser to sign in with GitHub
  or Google from then on; `account.disconnect("github")` takes it off.
- `account.acceptInvitation(token)`: join an organization with the account one
  is signed in to.
- `limits.listPage` and `endUsers.listPage`: one page, with the totals.
- `days` on `stats.get` (1 to 365; 30 when left out, see Changed).
- `mode` on an organization's `allowedModels`: `all`, or `select` for only the
  models named. `set` still takes `models` alone. To allow no model,
  `{ mode: "select", models: [] }`, the gateway must be of this release: an
  older one takes the empty list for every model, and its answer has no
  `mode`.
- `verifyWebhook(body, signature, apiKey)`: whether a webhook was signed for
  your key, from the raw body and its `X-Litegen-Signature` header. It is
  `false` for a body that is no text or bytes, such as the object a JSON
  parser leaves, and when the key is empty.
- `provider: "fal"` on `models.list`: one vendor's models. An unknown name is a 400
  (`unknown_provider`) that lists the ones there are.
- `available: true` on `models.list`: only the models whose provider is set up
  for the caller (`is_available`), so a generation would reach a vendor. The
  listing also keeps to the model allowlists of the limits that apply to the
  caller, as generations always have.
- `uploads.send(file)`: a file from your machine as a reference image, a source
  clip or a source mesh, by the `reference` it answers with. `uploads.create`
  and `uploads.put` are its two steps. References and sources take
  `{ type: "upload" }`.
- `admin.providers.importKeys`: copies provider keys from a file on the server
  into its database, encrypted, and answers with names and last-four hints,
  never a key. The operator lists the files it may read.
- `key` on each provider of `health.check()`: `accepted`, `refused` or
  `unknown` (the vendor couldn't be asked, which says nothing about the key).
  Every vendor is really asked now, with a request that costs nothing; most
  used to answer healthy unasked.
- `settings` on each provider of `providers.list`: what stands once beside its
  keys, such as Alibaba's region and workspace, or the bucket Bedrock writes
  videos to. `settings` on `orgs.providerCredentials.list` is what an
  organization stored of them; storing its keys again replaces them, so send
  them along.
- `credentials_extra` on a provider's config (`admin.providers`): what a vendor
  needs to know beside the key, such as Alibaba's `workspace_id`.
- `auth.me()` returns `MeResponse` (it returned `unknown`), and the types
  `MeResponse`, `MeOrg` and `MeUser`: the signed-in person, each organization
  they belong to with their `role` and the `permissions` it holds there, as
  the server checks them (the deployment's own, such as `system:config`, only
  in a single-tenant deployment's default organization), and the
  `active_org` and `active_app` (`string | null`) the request acts in.
- `needs_first_frame` on `RefRoleSpec`: on a video model's `last_frame` role,
  a last frame sent without a `first_frame` (or `init`) image is refused with
  `ref_role_required` (a `LiteGenAPIError` with `param: "reference_images"`)
  before anything is quoted or reserved.
- The video generation route's 502 is in the generated types: `vendor_error`
  (the vendor failed; `providerError` and `retryable` say more) and, on a
  model route, `provider_error` (no deployment was called; `retryable`).
- `package: "zip"` on `models3d.convert`: the answer is a zip
  (`application/zip`, `model.<to>.zip`) holding the converted file first and
  whatever goes beside it, such as an OBJ's `.mtl` and textures. The SDK hands
  the zip back unopened.
- `ktx2Textures` on `models3d.convert`: `"png"` (the default) re-encodes every
  KTX2 (Basis Universal) texture as PNG, and `"keep"` leaves it as it is when
  `to` is `glb` or `gltf`, which then require `KHR_texture_basisu`.
- `ktx2_textures` on 3D generation requests, and its type
  `Model3dKtx2Textures`: the same choice for delivery. `"keep"` with
  `keepOutputs: false` is refused (`option_needs_keeping`).
- `fbxLightUnits` and `usdLightUnits` on `models3d.convert`: the units FBX
  and USD light strengths are stored in at that end, `"photometric"` (the
  default; glTF's candela and lux) or `"blender"` (so the lights open in
  Blender as bright as the glTF does).
- `fbx_light_units` and `usd_light_units` on 3D generation requests, and
  their type `Model3dLightUnits`: the same choice, for when litegen reads the
  vendor's FBX or USD or writes one for the request.
- `daeMorphs` on `models3d.convert`, when `to` is `dae`: `"bake"` (the
  default) writes each mesh at its weights and drops the morph targets'
  animation, which every Collada reader opens; `"keep"` writes the targets as
  `<morph>` controllers with their weight animation, which SceneKit (Xcode)
  and Godot read and three.js and assimp refuse.
- `dae_morphs` on 3D generation requests, and its type `Model3dDaeMorphs`:
  the same choice for a Collada litegen writes for the request. `"keep"` with
  `keepOutputs: false` is refused (`option_needs_keeping`).
- `"usdc"` in `Model3dFormat`: a USD layer written as a binary crate, for
  `models3d.convert`'s `from` and `to` and for `output_formats`. `"usda"` and
  `"usdc"` each read either encoding.
- `usdzRoot` and `usdClips` on `models3d.convert`. `usdzRoot` (when `to` is
  `usdz`) writes the package's root layer as `"usda"` text (the default) or a
  `"usdc"` crate, as Apple's own packagers do. `usdClips` (when `to` is
  `usda`, `usdc` or `usdz`) keeps `"all"` clips as the variant set
  `Animation` or the `"first"` alone; by default all for usda and usdc, the
  first for usdz.
- `usdz_root` and `usd_clips` on 3D generation requests, and their types
  `Model3dUsdzRoot` and `Model3dUsdClips`: the same choices for a USD litegen
  writes for the request. `"usdc"` and `"all"` with `keepOutputs: false` are
  refused (`option_needs_keeping`).
- `output_packages` on 3D generation requests, and the `"package"` asset kind
  it delivers: one zip per requested container that has files to go beside
  its mesh.
- `FramesSetShape`, the type of `frames_set_shape` on a video model's
  `params.aspect_ratio`: whether a `first_frame`, `last_frame` or `init` image
  sets the clip's shape, so `aspect_ratio` is refused (or dropped in lax mode)
  beside one.
- On `ModelSchema` (`models.get`): `litegen_params` (read-only), the fields
  litegen applies to the model itself (`ground`, `center` and `height_m` on 3D
  models; `mask_grow_px`, `preserve_unmasked` and `feather_px` on mask and
  region editors) in the `ParamSpec` shape; `extra_params`, the types of its
  `extra_allowlist` keys; and `status`. A served schema may be posted back to
  `admin.models.create` or `replace` as it came.
- `ModelCapabilities.max_request_bytes` (the largest generation or quote body,
  25 MiB; on every listed model, so typed `number`, not optional),
  `PromptSpec.required_for_text_to_video`, `ProviderHealth.modality`,
  `GatewaySettings.cache_max_bytes` and the cache's `max_bytes` in force, and
  `strict` on `images.segment` requests.
- `admin.providers.patch(name, changes)` (`PATCH /v1/admin/providers/{name}`)
  and its body type `PatchProviderConfigRequest`, resolving to the
  `ProviderConfigView`: it changes some of a provider's runtime config and
  keeps the rest. A field sent is set, `null` clears it (it falls back to
  env/YAML) and a field left out keeps its stored value. A key left out or
  `null` keeps its stored value, and one sent as `""` removes it, so the
  env/YAML key applies again; a `model_mapping`, `extra_headers` or
  `options` sent replaces the stored one whole. `configure` (`PUT`) still
  replaces the whole config.
- `orgs.invitations.list(orgId)` (`GET /v1/orgs/{id}/invitations`): the
  org's invitations not yet accepted or expired, newest first, as
  `PendingInvitation[]` without their tokens; and
  `orgs.invitations.revoke(orgId, invitationId)`, resolving to `void` (404
  `invitation_not_found` when no invitation with that id waits in the org).
  To send a lost link again, revoke the invitation and invite anew. Both,
  like `orgs.members.invite`, take a signed-in session or the master key; an
  API key gets a 403 `session_required`.
- `orgs.members.invite` resolves to the exported `InviteResponse` (it
  resolved to `unknown`), as `users.invite` does, and `InviteResponse` gains
  `org_id`, `token` and `invite_url` (`string | null`). The token and link
  are shown only in this answer, and litegen sends no email, so hand one of
  them to the invitee; `invite_url` is `null` when the server has no
  `server.public_base_url` (build `/invite/{token}` on the dashboard's
  origin). A 400 is `cannot_invite_owner` or `invalid_email`.
- `expires_at` (`string | null`) and `is_active` on `PatchKeyBody`, the body
  of `keys.patch`.
- `delivery_id` (`string | null`) on `WebhookDelivery`
  (`keys.listWebhookDeliveries`): `whd-` and a UUID, the
  `X-Litegen-Delivery-Id` its receiver got, the same on every attempt of one
  delivery (`null` on attempts recorded before migration 029). Every attempt
  of one delivery shows the payload of its latest attempt.
- `keys.redeliverWebhookDelivery(id, deliveryId)`
  (`POST /v1/keys/{id}/webhook-deliveries/{delivery_id}/redeliver`): sends
  a delivery that ended (`delivered` or `failed`) again, as a fresh series
  of attempts under the same `delivery_id`, to the key's `webhook_url` of
  that moment, and resolves to its `WebhookDeliveryState` (`status` a
  `WebhookDeliveryStatus`: `pending`, `delivered` or `failed`), both types
  exported. It throws a 409 `delivery_pending` while the delivery is still
  being sent, a 429 `redeliver_too_soon` within a minute of its last
  redeliver (`retryAfterMs` says when to ask again), a 400
  `no_webhook_configured` or `invalid_webhook_url`, and a 404 for an
  unknown key or delivery.
- `LiteGenAPIError.body`: the error response's body as JSON, when it was
  JSON (optional).
- `users.passwordResetLink(id)` (`POST /v1/users/{id}/password-reset`),
  resolving to the exported `PasswordResetLink`. Its `token` and `reset_url`
  (`null` when the server has no `server.public_base_url`) are shown only in
  this answer and set the account's password once, until `expires_at` (an
  hour); litegen sends no email. The master key may, and so may a signed-in
  person who outranks the account in every org it belongs to, never for their
  own account; for a deactivated account only someone who may reactivate it,
  since confirming the link reactivates it. An API key gets a 403. A 403 is
  `forbidden_permission`, a 404 `user_not_found`.
- `org_id` on `AuditLogEntry`, absent from an entry filed under no org (in
  hosted mode, the master key's changes to the gateway and to accounts, and
  an account change by a person in no org), which only the master key reads;
  and `org_id` in the options of `audit.list` and `audit.exportCsv`: the
  master key reads another org's entries, and anyone else may name only
  their own (else a 403).
- `page` in the options of `logs.exportCsv` and `audit.exportCsv`: which
  10,000 rows of the log the file holds, the newest first.
- In the generated types: the redeliver route and `WebhookDeliveryState`;
  `cache_hit` on `RequestLog` and `SpendLogEntry` (whether the cache
  answered; a hit has a row of its own, at what it was charged),
  `GatewaySettings.cache_charge_hits` and `EffectiveCache.charge_hits`
  (whether a hit is charged the cached answer's price: by default it is,
  `false` makes hits free); `AuthConfigResponse.signup_open` (whether
  self-service signup is open: always in hosted mode, in single-tenant mode
  while no account exists) and `AuthConfigResponse.password_min_length` (the
  shortest password signup, invitations, password changes and resets
  accept), both required; `RefRoleSpec.not_with` (see Changed);
  `ParamSpecStringArray.returned_together`, on `output_formats`: the
  containers one vendor job returns together (Meshy's rig returns a glb and
  an fbx at once); `GatewaySettings.encrypt_provider_credentials`, which also
  encrypts each `extra_headers` value and the user info of `api_base` and of
  the URLs in `options` at rest (off by default; turning it on needs
  `LITEGEN__SECRETS_KEY`, else a 400 `secrets_key_missing`; unlike the other
  settings, a PUT that leaves it out keeps its stored value);
  `GatewaySettingsView.limits` and the exported `GatewaySettingLimits` and
  `SettingRange` (`min` and `max`, both allowed, for each numeric setting,
  as `PUT /v1/admin/settings` checks them); the 503 `HealthResponse` of
  `GET /health` (`status` `"degraded"`: a provider answered unhealthy); and
  the file routes' 410 (`files_deleted`, `vendor_file_gone`), 500, 502
  (`vendor_file_unreachable`) and 503 (`hook_failed`) answers, the signed
  route's 307.

### Changed

- A read (every `GET`, and `estimateCost`) that fails for the moment is sent
  again, twice at most: after a 429, 502, 503 or 504, or a lost connection. For
  the first failure to be thrown as before: `maxRetries: 0`. `health` is asked
  once whatever it says, and so is every change, unless it is billed and
  `maxRetries` is set.
- A lost connection throws a `LiteGenConnectionError`, a `LiteGenError`, where
  it threw the bare `TypeError` of `fetch`. That one is its `cause`. Its message
  tells a server that isn't there from a connection that was cut, after which a
  billed request may be made all the same, and says so; so does the error for a
  proxy's own 502 or 504. Browsers don't tell the two apart, nor does it there.
- An answer that isn't JSON throws a `LiteGenError` that names the address and
  what came, such as a dashboard's page, where it threw a bare `SyntaxError`,
  now its `cause`. A page in place of a CSV export is one as well, and a 404 or
  405 that isn't litegen's says that the address may be the wrong one.
- A wait for a job reads its state less often the longer it runs, unless you
  give an `intervalMs`: every 2 s for the first 20 s, then after a tenth of the
  time waited, at most 10 s. A job of ten minutes takes some 77 reads, not 300.
- A `LiteGenTimeoutError` says how long the request was given, by which option,
  and of a billed one that it may be made all the same.
- A `/v1` at the end of `baseUrl` is left off, so the address OpenAI's SDK is
  given works here too.
- `onError` hears only of an error that is thrown, not of one tried again.
- `stats.get` counts the last 30 days, where it counted everything the log
  holds, so the same call may answer less than it did, `total_cost_usd`
  included. Give it `days`, up to 365, to look further back, as for what an
  older project (`metadata`) has cost. The gateway counts, so an older SDK
  gets the 30 days too; `since` in the answer says from when.
- An error's `code` says what went wrong, and its `type` which family of
  errors that belongs to, where it often repeated the code, or said
  `request_error` or `auth_error`: a spent budget's is `quota_exceeded` now, a
  rate limit's `rate_limit_error`, a missing key's `not_found_error`. litegen's
  `docs/errors.md` lists every code. If you match one of these codes, match its
  new name:
  - `not_found_error` is `generation_not_found`, `asset_not_found`,
    `artifact_not_found`, `key_not_found`, `delivery_not_found` or
    `model_not_found`.
  - `forbidden` is `forbidden_permission` where your role or key lacks the
    permission, `session_required` where an API key asks for what only a
    person gets, and `no_active_org`. It is still the code for what isn't
    yours to do in any role, and for a scope you may not give a key.
  - `internal_error`, for a cancel that comes too late, is
    `generation_finished` or `generation_finishing`.
  - `provider_error`, for a kept file that can't be read, is
    `storage_unreadable`.
  - `invalid_request_error` is `provider_error` for a vendor's failure that
    another try won't mend, and `invalid_metadata_key` for a `metadata`
    filter. An unknown scope keeps it.
  - `invalid_credentials`, for an organization's vendor key that lacks a part,
    is `credentials_incomplete`.
  - `secrets_not_configured` is `secrets_key_missing`, as it already was on the
    gateway's own settings.
- An API key on `auth.me`, `account`, `orgs.list` and `orgs.create` is a 403
  (`session_required`), not a 401: the key is good, but stands for nobody. A
  wrong `current_password` on `account.patch` is a 400, not a 401.
- A revoked key stays revoked: `keys.unblock`, `keys.rotate` and `keys.patch`
  with `is_active: true` answer a 409 `key_revoked`, where the first and the
  last brought it back. And you can't unblock a key of your own that somebody
  else blocked (403 `blocked_by_another`), unless you are the organization's
  Owner.
- A management request with a field its route doesn't have, a misspelt one say,
  is a 400 `unknown_field` that names it and lists the ones there are. It used
  to be left out without a word.
- An `X-Litegen-Tags` or `X-Litegen-End-User` header that can't be read, or is
  too long, is a 400 `invalid_tags` or `invalid_end_user` before anything runs.
  The request used to go ahead without it, under no tag or end user.
- `from` and `to` on `logs.list`, `audit.list` and their CSV exports take a day
  (`2026-11-01`) as well as a time. One that is neither is a 400
  `invalid_date`. Both used to be ignored.
- In the types, `response_format` on an image request is `"url" | "b64_json"`,
  not any `string`, and `auth.acceptInvitation` needs a `password`. A request
  you build in a variable may need its type (`ImageGenerationRequest`) or
  `as const` to compile.
- `limits.list` and `endUsers.list` read page after page, since the server
  answers at most 500 rows at once. They return every row, as before. So do the
  lists of keys, users, organizations, applications, members, invitations,
  sessions and connected apps, of which it answers 10,000 at once.
- Every text a management request brings has a length: 256 characters for a name,
  2,048 for a URL, 16 KiB for `metadata`. A longer one is a 400
  `param_too_long`, and a body over 128 KiB a 413. What was stored before stays.
- `endUsers.limits.set`, and `limits` on `endUsers.create`, need a
  `max_budget_usd`, a number or `null`, while the gateway has a default budget
  for end users: 400 `invalid_limits` without it. Limits take the default's
  place, and a rate limit alone used to lift it.
- `AnimationRequest.name` is optional and may be `null`: litegen names a clip
  that leaves it out (`walk` after its preset, else `clip-<n>`).
- `health.ready()` resolves to the server's `ReadinessResponse` (`status`, and
  `checks` with `db` and the providers set up with the gateway's own keys)
  instead of `{ status }` alone.
- What `X-Litegen-Dropped-Params` covers: fields the request has no such name
  for too, one inside an object by its path, on the quotes, `images.segment`
  and the image 202 as well. It lists at most 32 names and ends with a
  `+N more` count past that; `parseDroppedParams`, `droppedParams` and
  `readResponseMeta` keep that entry.
- `LiteGenAPIError.retryable` comes with every router error, such as a 503
  `circuit_open` (the model keeps failing at its vendors, on a route or not, so
  litegen leaves them alone for a moment; `retryAfterMs` says how long), not
  only a vendor's. New codes callers may see:
  `circuit_open`, `cache_clear_incomplete` (`cache.clear`, 503),
  `request_unsupported`, `provider_not_configured`, `prompt_required`,
  `range_not_satisfiable` (416).
- `health.check()` resolves to the report a 503 carries, as to a 200's: the
  server answers 503 when a provider answered unhealthy (`status`
  `"degraded"`, with what each vendor answered), and the SDK used to throw
  it as a `LiteGenAPIError`. A 503 without that report (litegen's own error,
  or something in front of the gateway) still throws, as does any other
  error.
- `keys.patch` clears what it is sent as `null`: `token_quota`,
  `rpm_limit`, `webhook_url` and `expires_at`, where `null` used to change
  nothing. A field left out still stays as it is, and a `webhook_url` of
  `""` is stored as no webhook. `endUsers.update` clears `alias` and
  `metadata` in the same way.
- Webhooks: every delivery request carries `X-Litegen-Delivery-Id`, `whd-`
  and a UUID, the same on every attempt of one delivery. Delivery is at
  least once, so a receiver drops a repeat by that id; the signature covers
  the body, not this header. A job's webhook is saved with its outcome, so a
  restart loses none; a failed attempt is retried for about a day (13
  attempts) unless the receiver answers `410 Gone`, and each attempt is
  built when it is sent, so its signed links are fresh.
- Reference roles a model takes apart (`RefRoleSpec.not_with`, on every
  model whose vendor takes one or the other, such as Vidu's first and last
  frames or reference images) are refused together with `ref_role_conflict`
  (a `LiteGenAPIError` with `param: "reference_images"`) before anything is
  quoted or reserved. Where such a model's last frame also needs a first
  frame, a last frame sent with reference images is now `ref_role_conflict`
  (it was `ref_role_required`). `needs_first_frame` now also marks a
  `reference` role: Runway's Kling O3 models take reference images only from
  a first frame, so references without a `first_frame` (or `init`) image are
  refused with `ref_role_required` before the quote.
- A generation that keeps nothing (`keepOutputs: false`) converts nothing,
  so it is promised only what its vendor job returns (`returned_together`,
  else the one container asked for): asking for more is a 400
  `format_needs_keeping`. Its 3D files are the vendor's own links, each
  checked with a one-byte ranged request rather than downloaded;
  `size_bytes` is then the size the vendor's host reported, and
  `generations.assets()` lists them with `kept: false` (it said `true`).
- `images.submit` on a model route: the `wait` it asks for (`Prefer`) is
  honoured only when every deployment's vendor runs jobs, and it then also
  ends a deployment's call early (at most the deployment's
  `timeout_seconds`), resolving to the generation to come rather than
  waiting out the deployment's whole timeout.
- `admin.providers` answers show an `api_base` with user info as
  `https://[redacted]@host/v1`, and the URLs in `options` likewise. Sent
  back unchanged to `configure` or `patch`, such a URL keeps the one in
  force; any other `[redacted]` user info is a 400
  `invalid_provider_config`. `extra_headers` values are never shown, only
  their names (`extra_header_names`).
- Signing up, inviting and accepting an invitation that makes an account
  check that the email is an address: a 400 `invalid_email` otherwise.
- `LiteGenAPIError.param` names the field at fault on a `malformed_request`
  (a body the server can't read, such as a negative `feather_px`), and the
  message starts with that path; `param` was absent.

### Deprecated

- The `_dev_token` that `LITEGEN__DEV__EXPOSE_INVITE_TOKENS` adds to an
  invitation's answer: read `token` (or `invite_url`), which every answer
  carries.

### Removed

- The types `Organization` and `OrganizationMember`: no route answered them. An
  organization is an `OrgView` or an `OrgSummary`, a member a `MemberView`.
- From `components["schemas"]`: `Organization`, `OrganizationMember`,
  `ProviderConfig`, `ApiKeyEntry`, `CredentialEntry`, `ApiKey`, `User`,
  `Session`, `Invitation`, `PasswordReset`, `ModelRoute`, `Deployment`,
  `RoutingStrategy` and `CacheConfig`. They left the API's document, where no
  operation used them. `RouteSpec` and `RouteDeployment` describe a route, and
  the `RoutingStrategy` constant, which lists what its `strategy` takes, stays.
- `auth.oauthGithubCallback` and `auth.oauthGoogleCallback`: the server has no
  such routes any more. Both providers send the browser back to
  `/auth/redirect`, never to a call of the client's.

### Fixed

- `uploads.send`, `uploads.put` and `models3d.convert` throw a `TypeError` for
  anything but a file's content. In plain JavaScript a path or a stream went out
  as JSON text, was taken for the file, and only the picture made with it failed.
- With `http://` where the server wants `https://`, the error names the address
  to set. `fetch` follows the redirect without the key, so it said "Missing API
  key", or that the route takes no `GET`. A redirect that works goes on working.
- `timeoutMs: Infinity` waits without end. It gave up at once.
- An `authorization` in `defaultHeaders` and the client's `Authorization` were
  sent as one header with two values. The client's own takes its place, in
  whatever case the two are written.
- An error's `message` is never empty: the server's own, else the body's text,
  else `HTTP 502`. A body that wasn't JSON was dropped, and its status text is
  empty over HTTP/2, so a page showing `err.message` showed nothing.
- On Node a request may take as long as `timeoutMs` says. Node's own `fetch`
  gave up after 300 s (`TypeError: fetch failed`), under the default of 11.5
  minutes too, while the server went on and billed.
- `timeoutMs` covers reading the answer, not only waiting for it to begin. For
  a file being downloaded (`generations.downloadAsset` and `downloadSigned`,
  `logs.exportCsv`, `audit.exportCsv`) it is the longest silence, before the
  first byte or between two pieces, so a large file takes as long as it needs.
- The client's own polls end at their `timeoutMs` though a status read hangs,
  and read the status again when the connection breaks off in the middle of an
  answer.
- The types compile in a project that checks its libraries' types too (`tsc`
  without `skipLibCheck`). Two operations were called `transfer_owner`; an
  organization's is `operations["transfer_org_owner"]` now.
- A request or a poll leaves no listener on the `AbortSignal` it was given.
  A long poll left one for every request and every pause.
- A test webhook (`keys.testWebhook`) is signed like a job's webhook, so a
  receiver that checks signatures accepts it.
- In single-tenant mode the master key may list and invite users
  (`users.list`, `users.invite`), where it got a 403.
- A hosted `audit.list` with the master key answers the entries filed under
  no org, where it was a 403 `no active organization`.

## [0.1.0] - 2026-10-30

### Added

- `VERSION`, this package's version.
- Response headers: the `onResponse` client option sees every response,
  errors included; `readResponseMeta(headers)` reads litegen's headers (what
  lax mode dropped, the rate limit, an idempotent replay, `Retry-After`); and
  `LiteGenAPIError.headers` carries an error response's.
- `idempotencyKey` on every billed submit (`images.generate`,
  `videos.generate`, `models3d.generate`): the same key with the same request
  replays the first answer, billed once.
- `generations.assets(id)` and `generations.downloadAsset(id, index)`: every
  kept result, read with a litegen key.
- `generations.cancel(id)` resolves to a `CancelledGeneration`: the row as
  settled (refunded, so `cost_usd` 0) and `vendor_cancelled`.
- `metadata` on every generation and segmentation request, echoed on every
  answer; `logs.list({ metadata })` and `stats.get({ metadata })` filter by it.
- `images.segment`, background removal, partial edits (`region`, masks,
  `mask_prompt`, `layout`, `expand`, `preserve_unmasked`), native pixel art
  (`palette`, `directions`), output format and transparency.
- `models3d`: rigging, animation, texture, remesh, segment, placement,
  multiview-to-3D, `source_model`, and the measured `scene` manifest.
- Video: timed keyframes, sprite controls (`camera`, `audio`, `loop`),
  `extend`, `retake` and `video_edit` on a `source_video`, with `segments`.
- Vendor errors carry the vendor's own answer (`providerError`) and whether to
  retry (`retryable`); every error `code` is a string.

### Changed

- A request now waits `DEFAULT_TIMEOUT_MS` (6.5 minutes) by default, not
  60 s: a synchronous call can take three vendor attempts of up to 120 s.
- Polling now waits `JOB_DEFAULT_TIMEOUT_MS` (2 hours 5 minutes) for every
  job, not 5 minutes (30 for 3D): the server fails a job still running after
  2 hours itself. `MODEL3D_DEFAULT_TIMEOUT_MS` equals it.
- `stats.get` takes `(opts?, signal?)`; `stats.get(signal)` still works.

### Fixed

- An already-aborted signal no longer sends the request.
- A poll rides out transient failures (a 429, a 5xx, a dropped connection)
  instead of throwing on the first.

## [0.0.1]

Unpublished first cut, copied from source.
