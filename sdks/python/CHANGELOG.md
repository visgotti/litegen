# Changelog

Every release of `litegen-sdk`. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/spec/v2.0.0.html): until 1.0.0 a
minor release may change behaviour, and says how here.

## [Unreleased]

### Added

- `end_user=` and `tags=` on `images.generate`, `submit` and `segment`,
  `videos.generate`, `models3d.generate` and the three `estimate_cost`: which of
  your customers a request is for, in any alphabet, and labels to split spend
  by. A customer's budget, block and spend report count only what names them.
- `request_timeout=`, `max_retries=` and `extra_headers=` of one call, on the
  same methods. On a job, whose `timeout=` is how long to wait for it, the first
  and the last hold for each of its requests.
- `max_retries=` on the client: how often a request is sent again that failed
  for the moment (a 429, 502, 503 or 504, a connection refused or cut), after
  the server's `Retry-After`. Set, it holds for what is billed too: the client
  makes one `Idempotency-Key` for all tries of a request, so it is made and
  billed once, and a try cut off in the middle is answered with what the server
  made of it. Left out, only reads and prices are sent again (see Changed).
- Everything has types. `images.generate`, `submit`, `segment` and
  `estimate_cost`, and `videos.generate` and `estimate_cost`, name the fields
  they take (`ImageGenerateParams`, `VideoGenerateParams`,
  `ImageSegmentParams`), and every method the shape it answers: an
  `ImageGenerationResponse`, a `VideoGenerationResponse`, a `ModelInfo`, an
  `EntityLimits`, where 76 of 128 said `Any`. An editor completes them, and a
  type checker finds a misspelt field, `keys` and `limits` included. All of the
  API's schemas are in `litegen.types`.
- `fbx_encoding="ascii"` on `models3d.convert` writes an FBX as text, and a zip
  of a model and the files it names goes in as it is.
- `images.get_status(id)`, `images.wait_for_completion(id)` and
  `images.poll(id)`: the picture of an `images.submit` that answered with a
  generation to come, or of a `generate` whose vendor ran out of time, in the
  shape `generate` answers (`ImageGenerationState`).
- Lists to their end: `for generation in client.generations.iterate():` brings
  every row once, page after page, and `logs.iterate`, `audit.iterate`,
  `spend.iterate_logs` and `keys.iterate_webhook_deliveries` do the same with
  the filters of their lists. On the async client, `async for`.
- What one is looking for, on more lists: `logs.list` and its CSV export by
  `id=`, `media_type=`, `key_id=`, `user_id=`, `end_user=` and `tag=`;
  `generations.list` by `status=`, `media_type=`, `model=`, `key_id=`,
  `user_id=`, `end_user=`, `tag=`, `from_=` and `to=`; `keys.list` by `q=` (in the name, say) and
  `status=`; `audit.list` by `actor=` and `target_id=`; `spend.report` and
  `spend.logs` by `status=`; `models.list` by what a model can do (`supports=`)
  and its `task=`; `admin.models.list` by `provider=`, `media_type=`, `source=`
  and `disabled=`; `admin.org_limits.list_page` by `q=` (in the name, or how the
  id begins). The master key reads another organization's logs, generations and
  statistics with `org_id=`.
- Whose it was, by name: `key_name`, `user_email`, `end_user` and `tags` on the
  rows of `logs.list`; `key_name`, `user_email`, `org_name`, `app_name` and
  `error` on those of `spend.logs`; `name` on each group of `spend.report`;
  `entity_name` on limits; `owner` and `last_used_at` on the keys of `keys.list`.
- `actor_user_id` on the rows of `audit.list`: the account behind an entry.
- On `health.check()`: the server's `version`; `circuits`, what is left alone for
  a while because it kept failing; and of each provider its `keys` one by one,
  whether the account has credit, and how many requests failed lately.
- `keys.create("shop", scopes=["generate"], limits={"max_budget_usd": 20,
  "budget_duration": "1mo"})`: a key's scopes as a list, and its budget in the
  call that makes it.
- `keys.current()`: the key the client acts with, where it acts and what it may
  do.
- `limits.mine()`: all that limits the caller. Beside the rows of `limits.me()`
  it has the key's own quota, what it has spent and its requests a minute
  (`key`), and who allows it some models only (`models_restricted_by`). A key
  with nothing but a quota has no row, so `limits.me()` alone reads `[]`.
- `admin.providers.check(name)`: whether the vendor takes the key that is stored.
- `admin.test_alert()`: sends a test alert to the gateway's `alert_webhook_url`,
  and answers what became of it.
- `generations.download_thumbnail(id, index)`: a picture small, for the row of a
  list.
- `admin.orgs.suspend(org_id, reason=...)` and `admin.orgs.resume(org_id)`: stop
  an organization without deleting it, and let it go on.
- `account.patch(current_password=..., email=...)`: another address to sign in
  with.
- `request_id` on `LiteGenAPIError` and in `response_meta`: the server's
  `X-Request-Id`, which every line it logged about the request carries. Send
  your own with `extra_headers`.
- `generation_id` on `LiteGenAPIError`: the generation a failed request made,
  whose row is `logs.get(generation_id)`. On an image's `vendor_timeout`, the
  picture still to come.
- `LiteGenConnectionError`: nobody listens at the address, or the connection was
  cut. It names the address and the reason (see Changed).
- `id` on a video's job, as a 3D one has it.
- `model` on a route's deployment (`admin.routes.replace`): which of the
  provider's models it runs, when that isn't the one of the same name.
- `account` on both clients, for the person signed in: `get`, `patch` (a new
  password), `connect("github")` (where to go to sign in with it from then on),
  `disconnect("github")`, `accept_invitation(token)`,
  `list_sessions` and `revoke_session`. They take a person's session; an API
  key gets a 403 `session_required`.
- `model`, `provider`, `status`, `from_` and `to` on `logs.list`, beside
  `metadata`; and `logs.export_csv(...)` and `audit.export_csv(...)`, which take
  the filters of `list` and return the log as a CSV file's bytes: 10,000 rows a
  `page`, the newest first.
- `admin.org_limits`: what the gateway's operator lets each organization use, which
  its people see (`entity_type` `org_cap` in `limits.list` and `limits.me`) and
  can't change. Its budget counts only what runs on the gateway's own vendor
  keys. `default_org_max_budget_usd` and `default_org_budget_duration` in the
  gateway's settings hold for the ones without, and `follows_default` says so.
- `needs_setting` on a model: what its provider needs beside the key, such as the
  bucket Luma Ray 2 on Bedrock writes to. Without it the model isn't available.
- `logs.get(request_id)`: one request's log row.
- `audit.get(entry_id)`: one entry of the audit log. A list leaves out what is
  large, a long prompt or all that a change found and left, and names it in the
  row's `left_out`: `audit.get`, `logs.get` and `generations.get` have it.
- `keys.get_webhook_delivery(key_id, attempt_id)`: one attempt of a webhook
  delivery, with all that was sent and came back.
- `limits.list_page` and `end_users.list_page`: one page, with the totals.
- `days=` on `stats.get` (1 to 365; 30 when left out, see Changed), and
  `group_by="hour"` on `spend.report`, whose answer's `truncated` says when
  groups were left out.
- `status` and `revoked_at` on `ApiKeyDetail`.
- `verify_webhook(body, signature, api_key)`: whether a webhook was signed for
  your key, from the raw body and its `X-Litegen-Signature` header. It is
  `False` when the key is empty.
- `keys.create` takes `scopes`, `token_quota`, `rpm_limit`, `webhook_url` and
  `expires_at` beside the name, and answers an `ApiKeyCreatedResponse`;
  `keys.rotate(key_id)` gives a key a new secret (`RotatedKeyResponse`).
- `provider="fal"` on `models.list`: one vendor's models. An unknown name is a 400
  (`unknown_provider`) that lists the ones there are.
- `available=True` on `models.list`: only the models whose provider is set up
  for the caller (`is_available`), so a generation would reach a vendor. The
  listing also keeps to the model allowlists of the limits that apply to the
  caller, as generations always have.
- `uploads.send(file)` on both clients: a file from your machine (a path, or its
  bytes) as a reference image, a source clip or a source mesh, by the
  `reference` it answers with. `uploads.create` and `uploads.put` are its two
  steps. References and sources take `{"type": "upload"}`.
- `admin.providers.import_keys` on both clients: copies provider keys from a
  file on the server into its database, encrypted, and answers with names and
  last-four hints, never a key. The operator lists the files it may read.
- `key` on each provider of `health.check()`: `accepted`, `refused` or
  `unknown` (the vendor couldn't be asked, which says nothing about the key).
  Every vendor is really asked now, with a request that costs nothing; most
  used to answer healthy unasked.
- `credentials_extra` on a provider's config (`admin.providers`): what a vendor
  needs to know beside the key, such as Alibaba's `workspace_id`.
- `health.ready()` on the sync and async clients: the readiness probe
  (`GET /health/ready`, no credential needed), `{"status", "checks": {"db",
  "providers"}}`, as the TypeScript SDK's `health.ready()`. While the server
  is not ready, the 503 raises `LiteGenAPIError` (`status` 503) like any
  error.
- In the generated client: `MeResponse`, `MeOrg` and `MeUser`, so
  `api.auth.me` parses the signed-in person (each organization with the
  `role` and the `permissions` held there, as the server checks them;
  `active_org` and `active_app`) instead of returning nothing; and
  `RefRoleSpec.needs_first_frame`: on a video model's `last_frame` role, a
  last frame sent without a `first_frame` (or `init`) image is refused with
  `ref_role_required` (`param` `reference_images`) before anything is quoted.
- `package="zip"` on `models3d.convert`: the answer is a zip
  (`content_type` `application/zip`, `filename` `model.<to>.zip`) holding the
  converted file first and whatever goes beside it, such as an OBJ's `.mtl`
  and textures. The SDK returns the zip unopened.
- `ktx2_textures` on `models3d.convert`: `"png"` (the default) re-encodes every
  KTX2 (Basis Universal) texture as PNG, and `"keep"` leaves it as it is when
  `to_format` is `"glb"` or `"gltf"`, which then require `KHR_texture_basisu`.
- `ktx2_textures` on 3D generation requests, and its type
  `Model3dKtx2Textures`: the same choice for delivery. `"keep"` on a request
  that keeps nothing is refused (`option_needs_keeping`).
- `fbx_light_units` and `usd_light_units` on `models3d.convert`: the units FBX
  and USD light strengths are stored in at that end, `"photometric"` (the
  default; glTF's candela and lux) or `"blender"` (so the lights open in
  Blender as bright as the glTF does).
- `fbx_light_units` and `usd_light_units` on 3D generation requests, and
  their type `Model3dLightUnits`: the same choice, for when litegen reads the
  vendor's FBX or USD or writes one for the request.
- `dae_morphs` on `models3d.convert`, when `to_format` is `"dae"`: `"bake"`
  (the default) writes each mesh at its weights and drops the morph targets'
  animation, which every Collada reader opens; `"keep"` writes the targets as
  `<morph>` controllers with their weight animation, which SceneKit (Xcode)
  and Godot read and three.js and assimp refuse.
- `dae_morphs` on 3D generation requests, and its type `Model3dDaeMorphs`:
  the same choice for a Collada litegen writes for the request. `"keep"` on a
  request that keeps nothing is refused (`option_needs_keeping`).
- `"usdc"` in `Model3dFormat`: a USD layer written as a binary crate, for
  `models3d.convert`'s `from_format` and `to_format` and for
  `output_formats`. `"usda"` and `"usdc"` each read either encoding.
- `usdz_root` and `usd_clips` on `models3d.convert`. `usdz_root` (when
  `to_format` is `"usdz"`) writes the package's root layer as `"usda"` text
  (the default) or a `"usdc"` crate, as Apple's own packagers do. `usd_clips`
  (when `to_format` is `"usda"`, `"usdc"` or `"usdz"`) keeps `"all"` clips as
  the variant set `Animation` or the `"first"` alone; by default all for usda
  and usdc, the first for usdz.
- `usdz_root` and `usd_clips` on 3D generation requests, and their types
  `Model3dUsdzRoot` and `Model3dUsdClips`: the same choices for a USD litegen
  writes for the request. `"usdc"` and `"all"` on a request that keeps
  nothing are refused (`option_needs_keeping`).
- `output_packages` on 3D generation requests, and the `"package"` asset kind
  it delivers: one zip per requested container that has files to go beside
  its mesh.
- `FramesSetShape` in `litegen.types`, the values of `frames_set_shape` on a
  video model's `params.aspect_ratio`: whether a `first_frame`, `last_frame`
  or `init` image sets the clip's shape, so `aspect_ratio` is refused (or
  dropped in lax mode) beside one.
- In the generated models: `ModelSchema.litegen_params` (read-only on the
  server: the fields litegen applies to the model itself, in the `ParamSpec`
  shape), `extra_params` (the types of its `extra_allowlist` keys) and
  `status`; `ModelCapabilities.max_request_bytes` (required, as it is on
  every listed model, so the generated class takes it and its `from_dict`
  needs a server that sends it);
  `PromptSpec.required_for_text_to_video`;
  `ParamSpecAspectRatio.frames_set_shape`; `ProviderHealth.modality`
  (required, so the generated `from_dict` needs a server that sends it);
  `GatewaySettings.cache_max_bytes` and `EffectiveCache.max_bytes`;
  `ImageSegmentationRequest.strict`. A schema `models.get` served may be posted
  back to `admin.models.create` or `replace` as it came.
- `keys.patch(key_id, **fields)` on the sync and async clients
  (`PATCH /v1/keys/{id}`), typed by `UpdateApiKeyRequest`, returning the key
  as an `ApiKeyDetail`. It is a JSON merge patch: a field given is set, a
  field left out stays as it is, and `None` is sent as `null`, which clears
  `token_quota`, `rpm_limit`, `webhook_url` (`""` clears it too) and
  `expires_at`. `name`, `scopes` and `is_active` can't be cleared.
- `keys.list_webhook_deliveries(key_id, page=1, per_page=50)`
  (`GET /v1/keys/{id}/webhook-deliveries`): the key's delivery attempts,
  newest first, as a `WebhookDeliveryPage`. Each `WebhookDelivery` carries
  its `delivery_id`, `whd-` and a UUID: the `X-Litegen-Delivery-Id` its
  receiver got, the same on every attempt of one delivery (`None` on
  attempts recorded before migration 029). Every attempt of one delivery
  shows the payload of its latest attempt.
- `keys.redeliver_webhook_delivery(key_id, delivery_id)`
  (`POST /v1/keys/{id}/webhook-deliveries/{delivery_id}/redeliver`): sends
  a delivery that ended (`delivered` or `failed`) again, as a fresh series
  of attempts under the same `delivery_id`, to the key's `webhook_url` of
  that moment, and returns its `WebhookDeliveryState` (`status` a
  `WebhookDeliveryStatus`: `pending`, `delivered` or `failed`). It raises a
  409 `delivery_pending` while the delivery is still being sent, a 429
  `redeliver_too_soon` within a minute of its last redeliver (`retry_after`
  says when to ask again), a 400 `no_webhook_configured` or
  `invalid_webhook_url`, and a 404 for an unknown key or delivery.
- `audit.list(...)` (`GET /v1/audit`, `audit:read`), an `AuditLogPage`
  filtered by `actor_key_id`, `action`, `from_` and `to`. The master key
  reads another org's entries with `org_id`; anyone else may name only
  their own (else a 403). `AuditLogEntry.org_id` is absent from an entry
  filed under no org (in hosted mode, the master key's changes to the
  gateway and to accounts, and an account change by a person in no org);
  only the master key reads those, by naming no `org_id`.
- `admin.providers.patch(name, **fields)`
  (`PATCH /v1/admin/providers/{name}`), typed by
  `PatchProviderConfigRequest`, returning a `ProviderConfigView`: it changes
  some of a provider's runtime config and keeps the rest. A field given is
  set, `None` clears it (it falls back to env/YAML) and a field left out
  keeps its stored value. A secret (`api_key`, `api_keys`, `key_id`,
  `key_secret`) left out or `None` keeps its stored value, and one sent as
  `""` removes it, so the env/YAML one applies again; a `model_mapping`,
  `extra_headers` or `options` given replaces the stored one whole.
  `configure` (`PUT`) still replaces the whole config.
- `orgs.members.invite(org_id, email=..., role=...)`
  (`POST /v1/orgs/{id}/members`), returning the new invitation as an
  `InviteResponse`. Its `token` and `invite_url` are shown only in this
  answer, and litegen sends no email, so hand one of them to the invitee;
  `invite_url` is `None` when the server has no `server.public_base_url`
  (build `/invite/{token}` on the dashboard's origin). A 400 is
  `cannot_invite_owner` or `invalid_email`.
- `orgs.invitations.list(org_id)` (`GET /v1/orgs/{id}/invitations`): the
  org's invitations not yet accepted or expired, newest first, as
  `PendingInvitation`s without their tokens; and
  `orgs.invitations.revoke(org_id, invitation_id)`, which returns `None`
  (404 `invitation_not_found` when no invitation with that id waits in the
  org). To send a lost link again, revoke the invitation and invite anew.
  The `orgs` methods take the master key or a signed-in person's session;
  an API key gets a 403 `session_required`.
- `users.password_reset_link(user_id)`
  (`POST /v1/users/{id}/password-reset`), returning a `PasswordResetLink`.
  Its `token` and `reset_url` (`None` when the server has no
  `server.public_base_url`) are shown only in this answer and set the
  account's password once, until `expires_at` (an hour); litegen sends no
  email. The master key may, and so may a signed-in person who outranks the
  account in every org it belongs to, never for their own account; for a
  deactivated account only someone who may reactivate it, since confirming the
  link reactivates it. An API key gets a 403. A 403 is
  `forbidden_permission`, a 404 `user_not_found`.
- `LiteGenAPIError.body`: the error response's body parsed as JSON, when it
  was JSON (what the server answered with the status), else `None`.
- Typed answers: `logs.list` returns a `RequestLogPage`, `spend.logs` a
  `SpendLogPage`, and `admin.settings.get` and `update` a
  `GatewaySettingsView` (its `settings` a `GatewaySettings`, with
  `AccessSettings`, `EffectiveCache`, `EffectiveRetries`, `EffectiveBreaker`,
  `GatewaySettingLimits` and `SettingRange`, and the `AccessMode`,
  `OwnerScope` and `SignedLinks` literals); `admin.settings.update` takes
  `GatewaySettings`' keys. Request and spend log rows carry `cache_hit`
  (whether the cache answered; a hit has a row of its own, at what it was
  charged), and the settings `cache_charge_hits`, in force `charge_hits`:
  whether a hit is charged the cached answer's price (by default it is;
  `False` makes hits free).
- In `litegen.types`, held to `sdks/openapi.json` like the 3D types:
  `UpdateApiKeyRequest`, `ApiKeyDetail`, `UpdateEndUserRequest`,
  `WebhookDelivery`, `WebhookDeliveryPage`, `WebhookDeliveryState`,
  `WebhookDeliveryStatus`, `AuditLogEntry`, `AuditLogPage`,
  `PatchProviderConfigRequest`, `ProviderConfigView`, `InviteResponse`,
  `PendingInvitation`, `Role`, `PasswordResetLink` and the log and settings
  types above.
- In the generated client: `admin_patch_provider`, `list_invitations`,
  `revoke_invitation`, `redeliver_webhook_delivery` and
  `issue_password_reset`, with the models `PatchProviderConfigRequest`,
  `PendingInvitation`, `WebhookDeliveryState`, `WebhookDeliveryStatus` and
  `PasswordResetLink`; `RequestLog.cache_hit`, `SpendLogEntry.cache_hit`,
  `GatewaySettings.cache_charge_hits` and `EffectiveCache.charge_hits`;
  `AuthConfigResponse.signup_open` (whether self-service signup is open:
  always in hosted mode, in single-tenant mode while no account exists) and
  `AuthConfigResponse.password_min_length` (the shortest password signup,
  invitations, password changes and resets accept), both required, so the
  generated `from_dict` needs a server that sends them; `InviteResponse.org_id`, `token` and `invite_url`
  (required, so the generated `from_dict` needs a server that sends them;
  `invite_url` may be `None`), so `invite_member` parses its 200 (it
  returned nothing) and `invite_user`'s answer carries the token;
  `list_audit`'s `org_id`; `WebhookDelivery.delivery_id`;
  `RefRoleSpec.not_with` (see Changed);
  `ParamSpecStringArray.returned_together`, on `output_formats`: the
  containers one vendor job returns together (Meshy's rig returns a glb and
  an fbx at once); `GatewaySettings.encrypt_provider_credentials`, which
  also encrypts each `extra_headers` value and the user info of `api_base`
  and of the URLs in `options` at rest (off by default; turning it on needs
  `LITEGEN__SECRETS_KEY`, else a 400 `secrets_key_missing`; unlike the other
  settings, a PUT that leaves it out keeps its stored value);
  `GatewaySettingsView.limits` (`GatewaySettingLimits`: a `SettingRange`,
  `min` and `max`, both allowed, for each numeric setting, as
  `PUT /v1/admin/settings` checks them); `health_check` parses the 503
  (`status` `"degraded"`: a provider answered unhealthy) as a
  `HealthResponse`; and the file routes document their 410
  (`files_deleted`, `vendor_file_gone`), 500, 502
  (`vendor_file_unreachable`) and 503 (`hook_failed`) answers, the signed
  route its 307.

### Changed

- A read (every `GET`, and `estimate_cost`) that fails for the moment is sent
  again, twice at most: after a 429, 502, 503 or 504, or a lost connection. For
  the first failure to be raised as before: `max_retries=0`. `health` is asked
  once whatever it says, and so is every change, unless it is billed and
  `max_retries` is set.
- A lost connection raises a `LiteGenConnectionError`. It is a `LiteGenError`
  and an `httpx.TransportError`, but no longer an `httpx.ConnectError`,
  `ReadError` or `RemoteProtocolError`: that one is its `__cause__`. Its message
  tells a server that isn't there from a connection that was cut, after which a
  billed request may be made all the same, and says so; so does the error for a
  proxy's own 502 or 504.
- An answer that isn't JSON raises a `LiteGenError` that names the address and
  what came, such as a dashboard's page, which was returned as `bytes`, as if it
  were the list asked for. A page in place of a CSV export is one as well, and a
  404 or 405 that isn't litegen's says that the address may be the wrong one.
- A wait for a job reads its state less often the longer it runs, unless you
  give an `interval`: every 2 s for the first 20 s, then after a tenth of the
  time waited, at most 10 s. A job of ten minutes takes some 77 reads, not 300.
- A `LiteGenTimeoutError` says how long the request was given, by which option,
  and of a billed one that it may be made all the same. It said `timed out`.
- A `/v1` at the end of `base_url` is left off, so the address OpenAI's SDK is
  given works here too.
- `import litegen` takes about half as long. The generated classes it has
  at its top level (`litegen.ImageGenerationRequest` and 45 more, which no
  method answers) are loaded when you ask for one, and a type checker is no
  longer told of them: what the client answers is in `litegen.types`.
- `stats.get` counts the last 30 days, where it counted everything the log
  holds, so the same call may answer less than it did, `total_cost_usd`
  included. Give it `days=`, up to 365, to look further back, as for what an
  older project (`metadata=`) has cost. The gateway counts, so an older SDK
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
- A revoked key stays revoked: `keys.unblock`, and `keys.patch` with
  `is_active=True`, raise a 409 `key_revoked` where they brought it back, and
  so does `keys.rotate`. And you can't unblock a key of your own that somebody
  else blocked (403 `blocked_by_another`), unless you are the organization's
  Owner.
- A management request with a field its route doesn't have, a misspelt one say,
  is a 400 `unknown_field` that names it and lists the ones there are. It used
  to be left out without a word.
- An `X-Litegen-Tags` or `X-Litegen-End-User` header that can't be read, or is
  too long, is a 400 `invalid_tags` or `invalid_end_user` before anything runs.
  The request used to go ahead without it, under no tag or end user.
- `end_users.update` sends `None` as `null`, which clears `alias` and
  `metadata`, as `keys.patch` does. It used to leave the field out: leave out
  what should stay as it is.
- A client whose `default_headers` hold a person's session (the cookie
  `litegen_session`) no longer sends the `LITEGEN_API_KEY` of its environment
  beside it. The server reads a key first, so it acted for the key. An
  `api_key` you pass is still sent.
- In the generated client, `response_format` on an `ImageGenerationRequest` is
  an `ImageResponseFormat` (`URL` or `B64_JSON`), not a `str`, and
  `AcceptInvitationRequest` needs its `password`. `images.generate` takes
  `response_format="url"` as before, and so does `from_dict`.
- `limits.list` and `end_users.list` read page after page, since the server
  answers at most 500 rows at once. They return every row, as before. So do the
  lists of keys, invitations, sessions and connected apps, of which it answers
  10,000 at once.
- Every text a management request brings has a length: 256 characters for a name,
  2,048 for a URL, 16 KiB for `metadata`. A longer one is a 400
  `param_too_long`, and a body over 128 KiB a 413. What was stored before stays.
- `end_users.set_limits`, and `limits` on `end_users.create`, need a
  `max_budget_usd`, a number or `None`, while the gateway has a default budget
  for end users: 400 `invalid_limits` without it. Limits take the default's
  place, and a rate limit alone used to lift it.
- `AnimationRequest.name` is `NotRequired[str | None]`: litegen names a clip
  that leaves it out (`walk` after its preset, else `clip-<n>`).
- What `X-Litegen-Dropped-Params` covers: fields the request has no such name
  for too, one inside an object by its path, on the quotes, `images.segment`
  and the image 202 as well. It lists at most 32 names and ends with a
  `+N more` count past that; `dropped_params` and `response_meta` keep that
  entry.
- `LiteGenAPIError.retryable` comes with every router error, such as a 503
  `circuit_open` (the model keeps failing at its vendors, on a route or not, so
  litegen leaves them alone for a moment; `retry_after` says how long), not
  only a vendor's. New codes callers may see:
  `circuit_open`, `cache_clear_incomplete` (`cache.clear`, 503),
  `request_unsupported` and `prompt_required` (both `LiteGenValidationError`),
  `provider_not_configured`, `range_not_satisfiable` (416).
- `health.check()` returns the report a 503 carries, as it returns a 200's:
  the server answers 503 when a provider answered unhealthy (`status`
  `"degraded"`, with what each vendor answered), and the SDK used to raise
  it as a `LiteGenAPIError` whose message held the report's JSON. Any other
  error still raises, a 503 that is litegen's `{"error": …}` included.
- The key PATCH clears what it is sent as `null`: `token_quota`,
  `rpm_limit`, `webhook_url` and `expires_at`, where `null` used to change
  nothing. A field left out still stays as it is, and a `webhook_url` of
  `""` is stored as no webhook.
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
  (`param` `reference_images`) before anything is quoted or reserved. Where
  such a model's last frame also needs a first frame, a last frame sent with
  reference images is now `ref_role_conflict` (it was `ref_role_required`).
  `needs_first_frame`
  now also marks a `reference` role: Runway's Kling O3 models take reference
  images only from a first frame, so references without a `first_frame` (or
  `init`) image are refused with `ref_role_required` before the quote.
- A generation that keeps nothing (`keep_outputs=False`) converts nothing,
  so it is promised only what its vendor job returns (`returned_together`,
  else the one container asked for): asking for more is a 400
  `format_needs_keeping`. Its 3D files are the vendor's own links, each
  checked with a one-byte ranged request rather than downloaded;
  `size_bytes` is then the size the vendor's host reported, and
  `generations.assets()` lists them with `kept: False` (it said `True`).
- `images.submit` on a model route: the wait it asks for (`Prefer`) is
  honoured only when every deployment's vendor runs jobs, and it then also
  ends a deployment's call early (at most the deployment's
  `timeout_seconds`), answering with the generation to come rather than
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
  message starts with that path; `param` was `None`.

### Deprecated

- The `_dev_token` that `LITEGEN__DEV__EXPOSE_INVITE_TOKENS` adds to an
  invitation's answer: read `token` (or `invite_url`), which every answer
  carries.

### Removed

- `ApiKey` and `RoutingStrategy`, at `litegen.*`. A key is an `ApiKeyDetail`
  (`litegen.types`), as `keys.get` returns it. A route for
  `admin.routes.replace` is a dict, and its `strategy` one of the four words
  the method lists.
- With them, in `litegen._generated.models`: `ApiKeyEntry`, `CredentialEntry`,
  `ProviderConfig`, `Organization`, `OrganizationMember`, `User`, `Session`,
  `Invitation`, `PasswordReset`, `ModelRoute`, `Deployment` and `CacheConfig`.
  They left the API's document, where no operation used them.
- `github_callback` and `google_callback` in `litegen._generated.api.auth`: the
  server has no such routes any more. In `litegen._generated.api.organizations`,
  `transfer_owner` is called `transfer_org_owner` now.
- The `additional_properties` bag of nine generated models, whose schemas
  now refuse unknown keys (`additionalProperties: false`): `ModelSchema`,
  `CapabilityModelPricing`, `ModelCapabilityFlags`, `PromptSpec`,
  `RefInputSpec` and `RefRoleSpec` (also re-exported at `litegen.*`), and
  `NativeOrientation`, `AnimationPresetSpec` and `TextToMotionSpec` in
  `litegen._generated.models`. They lose `additional_properties`,
  `additional_keys`, `obj[key]`, `obj[key] = value`, `del obj[key]` and
  `key in obj`; `from_dict` drops a key the schema does not name instead of
  keeping it, and `to_dict` sends declared fields only.

### Fixed

- `models3d.convert` takes a path, as `uploads.send` does. A `Path` was sent by
  its name, as if that were the mesh. Both take a `bytearray` and a `memoryview`.
- A request that never got a connection in its time says so, and no longer that
  it may still be made and billed.
- A kept file whose type is JSON is downloaded as its bytes, as any other is, and
  no longer parsed.
- A filter that `spend.report` or `spend.logs` doesn't have is a `TypeError`. It
  was sent along and passed over, so a misspelt one counted everything.
- `mypy --strict` takes `from litegen import LiteGenClient`. It said that the
  package doesn't export the name.
- An `authorization` in `default_headers` beside an `api_key` was sent as one
  header with two values, unless it was written `Authorization`.
- `generations.download_signed` follows a redirect to the file, as
  `download_asset` does.
- The package says that it is typed (`py.typed`): mypy read every name of it as
  `Any`. And it no longer installs `pydantic`, which it never used.
- `LiteGenValidationError` is raised only for a request refused as it stands (a
  400, 404, 410 or 422). A 503 `server_at_capacity`, a 408 or a 413 of type
  `validation_error` is a plain `LiteGenAPIError`: a program that gives up on
  the first class no longer gives up on a server that is full for a moment.
- An error's message is never empty and never a proxy's web page: the server's
  own message, else the body's text, else `HTTP 502 Bad Gateway`. An `error`
  that isn't an object no longer breaks the client.
- A redirect raises `LiteGenAPIError` (`status` 301, 308, …) naming where it
  points. It used to be returned as an answer, so with an `http://` base URL
  behind a proxy that redirects to https, `keys.revoke` seemed to work and
  revoked nothing. Set `base_url` to the address that answers.
- A job whose submit you stopped waiting for is not submitted, and billed,
  again. On the async client the request runs on when a wait for it is
  cancelled (`asyncio.wait_for(job.submitted, 5)`), and using the job again
  gets its answer. On the sync client, using a job whose submit was interrupted
  (Ctrl-C) raises `LiteGenError`.
- A poll ends at its `timeout` though a status read hangs: the read is given no
  more than the time left. One read could take the client's whole request
  timeout, 11.5 minutes by default.
- `videos.get_status` and `keys.revoke` percent-encode the id they are given,
  as every other method does.
- A test webhook (`POST /v1/keys/{id}/test-webhook`) is signed like a job's
  webhook, so a receiver that checks signatures accepts it.
- In single-tenant mode the master key may list and invite users (`GET` and
  `POST /v1/users`), where it got a 403.
- A hosted `GET /v1/audit` with the master key answers the entries filed
  under no org, where it was a 403 `no active organization`.

## [0.1.0] - 2026-10-30

### Added

- Response headers: the `on_response` client option is called with every
  `httpx.Response`, errors included; `response_meta(headers)` reads litegen's
  headers (what lax mode dropped, the rate limit, an idempotent replay,
  `Retry-After`); and `LiteGenAPIError.headers` carries an error response's.
- `idempotency_key` on every billed submit: the same key with the same
  request replays the first answer, billed once.
- `generations.assets(id)` and `generations.download_asset(id, index)`.
- `generations.cancel(id)` returns a `CancelledGeneration`: the row as
  settled (refunded, so `cost_usd` 0) and `vendor_cancelled`.
- `metadata` on every generation and segmentation request, echoed on every
  answer; `logs.list(metadata=...)` and `stats.get(metadata=...)` filter by it.
- `images.segment`, background removal, partial edits, native pixel art,
  output format and transparency; `models3d` rigging, animation, operations,
  placement, multiview and `source_model`; video keyframes, sprite controls
  and source-video operations.
- Vendor errors carry the vendor's own answer (`provider_error`) and whether
  to retry (`retryable`).

### Changed

- A request now waits `DEFAULT_TIMEOUT` (390 s) by default, not 60 s: a
  synchronous call can take three vendor attempts of up to 120 s.
- Polling now waits `JOB_DEFAULT_TIMEOUT` (2 hours 5 minutes) for every job,
  not 300 s (1800 for 3D): the server fails a job still running after 2 hours
  itself. `MODEL3D_DEFAULT_TIMEOUT` equals it.
- The package version is 0.1.0 in `pyproject.toml` as in `__version__`.

### Fixed

- A failed submit is never sent again.
- A poll rides out transient failures instead of raising on the first.

## [0.0.1]

Unpublished first cut, copied from source.
