# Error codes

Every error answer has one shape:

```json
{ "error": { "message": "model 'gpt-image-2.6-flare' not found. Did you mean openai/gpt-image-2.6-flare?", "type": "validation_error", "code": "model_not_found", "param": "model" } }
```

- **`code`** says what went wrong. Match on it: a code keeps its meaning.
- **`message`** is for a person. Its words can change.
- **`param`**, where there is one, names the field, as a path (`reference_images[0].role`).
- **`type`** is the family of a code: `quota_exceeded` for every 402, `forbidden` for a 403, `rate_limit_error` for a 429. Until 23 December 2026
  it repeated the code.
- **`retryable`** says whether to send the same request again, on every 429, on every failed generation, and on a 503 that turned a request away
  before anything was done. It is `false` wherever a vendor may have made what was asked for, and bills it, as after a `vendor_timeout`. Where
  litegen knows when, `Retry-After` says so.
- **The header `x-should-retry`**, `true` or `false`, says the same and is on every error. OpenAI's SDKs obey it: without it they send a 408,
  a 409, a 429 and any 5xx again by themselves.
- **`generation_id`**, on a generation that failed, is its id in the request log (`GET /v1/logs/{id}`).

Every answer, an error or not, has the header `X-Request-Id`: the id the request came with in that header, if that is 1 to 128 visible ASCII
characters, else a new one. The server's own log has the same id on each line about the request ([monitoring.md](monitoring.md)), so quote it when
you ask whoever runs the server why something failed.

This page lists every code, with the status it comes with. A test holds it to the source.

## Any request

| Code | Status | What it means |
|---|---|---|
| `unknown_route` | 404 | litegen has no such address. The message names the one that was probably meant. |
| `method_not_allowed` | 405 | The address takes other methods. The `Allow` header names them. |
| `malformed_request` | 400, 422 | The request isn't what this route takes. 400: the body isn't JSON, or the path or query can't be read. 422: a field of the body is missing or of the wrong type (400 on the generation routes). |
| `unknown_field` | 400 | The query has a parameter this route doesn't take, or the body of a management request a field it doesn't have. The message lists the ones it takes. An answer of a `GET` may be sent back whole, with changes: this then names what was changed in it that the request doesn't set ([management-api.md](management-api.md#limits-and-budgets)). |
| `unsupported_media_type` | 415 | The body isn't sent as JSON, with `Content-Type: application/json`. |
| `nul_character` | 400 | A text, or the address (`%00`), holds the character U+0000, which can't be stored. |
| `too_many_values` | 413 | The JSON holds more values than litegen reads in one request (50,000). |
| `malformed_multipart` | 400 | The form can't be read. |
| `body_unreadable` | 400 | The connection broke while the body arrived. |
| `body_timeout` | 408 | The body took too long to arrive. |
| `body_too_large` | 413 | The body is over this route's limit, which the message names. |
| `forbidden_origin` | 403 | A web page sent this that may not call litegen: at the MCP endpoints, and everywhere at a server without a master key. The message, or [the MCP page](mcp/troubleshooting.md), says where to name it. |
| `forbidden_host` | 403 | The request came to a server without a master key, under a name that isn't the server's. The message says how it learns its name. |
| `rate_limit_exceeded` | 429 | A limit on requests a minute: the key's, or one that covers it. Or the one on asking vendors about an organization's stored keys. |
| `rate_limit_unverifiable` | 503 | Redis, which counts the requests, didn't answer, and this deployment refuses what it can't count. |
| `server_at_capacity` | 503 | litegen has as much in hand as it takes at once. |
| `service_unavailable` | 503 | Something litegen needs, its database or Redis, can't be used just now. Ask again after `Retry-After`. If that was a change (a `POST`, a `PATCH`), it may have been made before the database went: `x-should-retry` is `false` then, so look first. |
| `internal_error` | 500 | A fault of litegen's own. The server's log has the cause. |
| `not_implemented` | 501 | This deployment's database has no room for budgets, end users or stored settings. |

With an `Idempotency-Key` (what was refused before a vendor was called, or failed in a way that may pass and left nothing made, doesn't spend the key: send
it again with the same one):

| Code | Status | What it means |
|---|---|---|
| `idempotency_key_invalid` | 400 | The key isn't 1 to 255 visible ASCII characters. |
| `idempotency_key_reused` | 409 | The key came with a different request before. Send a new one. |
| `idempotency_request_in_progress` | 409 | The first request with this key is still running. Ask again shortly (`Retry-After`). |
| `idempotency_unavailable` | 503 | The key's record couldn't be read, or the file of the image it was answered with, so nothing ran. |

A key that was answered with an image says 410 `files_deleted` once that image is deleted. Send a new key to have another made.

## A generation, before anything runs

None of these reaches a vendor or costs anything.

| Code | Status | What it means |
|---|---|---|
| `model_not_found` | 404 | No model has this id. The message names up to three that it may mean, of those the caller may use. |
| `model_retired` | 410 | The vendor has shut the model down. `replaced_by` names its successor. |
| `model_media_type_mismatch` | 400 | The model makes another kind of media. The message names its route. |
| `model_task_mismatch` | 400 | The model does another task (it edits, rigs or segments). The message names its route. |
| `capability_unsupported` | 400 | The model can't do what the request amounts to, such as text alone on a model that needs an image. |
| `request_unsupported` | 400 | The vendor doesn't take this combination. The message says which rule. |
| `validation_error` | 400 | A rule with no code of its own. The message says which. |
| `prompt_required`, `prompt_too_short`, `prompt_too_long` | 400 | The prompt is missing, or outside the model's length (200,000 characters where the model names none). |
| `prompt_out_of_bounds` | 400 | A segmentation point or box lies outside the image. |
| `param_required` | 400 | A field this model needs is missing. |
| `param_unsupported` | 400 | The model doesn't take this parameter: the message lists those it does, and says how to find a model that takes it. Or the request has no such field: where another API has it by that name, the message says where it goes here. With `strict: false` it is dropped and named in `X-Litegen-Dropped-Params`. |
| `param_enum_mismatch` | 400 | The value isn't one the model takes. The message lists them. |
| `param_out_of_range` | 400 | The number, size or count is outside the model's bounds. The message gives them. |
| `param_invalid` | 400 | The value has the wrong form. The path of a file on your computer is one, where its address or its base64 goes: send the file as an [upload](uploads.md). So is a `data:` URI sent as a URL that holds no file in base64. The message says what to send. |
| `param_too_long`, `param_too_many` | 400 | The text or the list is longer than the model takes. A segmentation's text prompt has at most 4,000 characters, a reference's URL 8,192, and `extra` 64 KiB as JSON. On any other route: a text is longer than its field may be, a name of over 256 characters, say, or free JSON is larger (`metadata`: 16 KiB). The message says how much it may have. |
| `param_repeated` | 400 | A query parameter is given twice. |
| `param_conflict` | 400 | Two parameters exclude each other. |
| `extra_key_unsupported` | 400 | `extra` holds a key the model doesn't pass on. |
| `expand_unsupported` | 400 | The model can't widen an image this way. |
| `animation_name_invalid`, `animation_clip_invalid` | 400 | An animation clip's name or settings can't be used. |

Reference images, masks and regions:

| Code | Status | What it means |
|---|---|---|
| `ref_role_unknown` | 400 | The model has no such role for a reference image: the message lists the ones it has. Or it takes no images at all. |
| `ref_role_required` | 400 | A role the model needs is missing. |
| `ref_role_conflict` | 400 | Two roles exclude each other. |
| `ref_role_count_out_of_range` | 400 | Too few or too many images in one role. |
| `ref_total_exceeded` | 400 | Too many reference images in all. |
| `image_unreadable` | 400 | The image to segment, or the one a mask or a region edits, can't be decoded, or holds far more than a picture of its size does (a GIF with a much larger frame, say). Any other reference image that can't be fetched or decoded is a `validation_error`. |
| `image_too_large` | 400 | The image to edit has more pixels than litegen decodes ([how many](gateway-settings.md#memory)); the message says how many it may have. So is one that holds far more than a picture of its size does: save it again as a PNG or a JPEG. A reference image by URL that is over 20 MiB is a `validation_error`. |
| `init_required` | 400 | A mask or a region edits an `init` image, and there is none. Or an edit came to `/v1/images/edits` without a picture. |
| `mask_size_mismatch` | 400 | The mask isn't the size of the `init` image. |
| `mask_ambiguous` | 400 | The mask is partly transparent. Send it opaque: white to edit, black to keep. At `/v1/images/edits`, which takes OpenAI's masks, it is the other way round: the mask has no transparent part, which marks what to edit there. |
| `region_out_of_bounds` | 400 | The region lies outside the image. |
| `region_too_small` | 422 | The region is smaller than the vendor takes. |
| `keyframe_time_required`, `keyframe_time_out_of_range` | 400 | A keyframe has no `time_s`, or one outside the clip. |
| `keyframe_off_grid`, `keyframe_timing_uneven` | 400 | The model can't place a keyframe at that moment. |

A source clip or 3D model:

| Code | Status | What it means |
|---|---|---|
| `source_video_required`, `source_model_required` | 400 | The model works on a clip or a 3D model, and there is none. |
| `source_format_required` | 400 | A 3D model that isn't a generation of litegen's needs its format named. |
| `source_format_unsupported` | 400, 422 | litegen or the vendor can't read this format. |
| `source_not_found` | 404 | The generation or upload it names doesn't exist, or isn't yours. |
| `source_not_ready` | 409 | The generation it names hasn't finished. |
| `source_unreachable` | 422 | The file can't be fetched. |
| `source_unavailable` | 503 | The generation or upload it names can't be looked up or read from its storage just now, or an image can't be stored for a vendor that takes only links. Try again. |
| `source_too_large`, `source_too_many_faces` | 422 | The clip or the 3D model is over what the model takes, or a 3D model is over [what a server with little memory works on](gateway-settings.md#memory), by its size or by what it takes to read, or the files the request names are together more than litegen holds for one request ([gateway-settings.md](gateway-settings.md#server-limits-set-at-startup)). The message says how much that is. |
| `source_not_rigged`, `source_not_textured`, `not_riggable` | 422 | The step needs a skeleton or a texture, or the vendor can't rig this shape. |
| `source_not_chainable` | 400, 422 | The vendor continues only from its own job, and this source isn't one: a clip (400) or a 3D model (422). |

Keeping nothing (`X-Litegen-Keep-Outputs: false`):

| Code | Status | What it means |
|---|---|---|
| `invalid_keep_outputs_header` | 400 | The header takes only `false`. |
| `keep_outputs_unsupported` | 400 | The vendor gives no link to hand out, so litegen would have to keep the file. |
| `format_needs_keeping`, `option_needs_keeping` | 400 | litegen makes this format or option from a file it keeps. |

Limits and money:

| Code | Status | What it means |
|---|---|---|
| `quota_exceeded` | 402 | The key's quota doesn't cover the request. The message says what that needs and what is left. A quota is for the key's whole life and never starts again, as a budget by the month does. |
| `budget_exceeded` | 402 | A budget the request counts against doesn't cover it. The message says whose, what the request needs, what is left and when it starts again. If it is the gateway's for your organization, a vendor key of your organization's own gets around it. |
| `model_not_allowed` | 403 | The organization, the application, a limit or the gateway doesn't allow the model. A quote answers this too. |
| `end_user_blocked` | 403 | The end user is blocked. |
| `invalid_end_user`, `invalid_tags` | 400 | `X-Litegen-End-User` or `X-Litegen-Tags` can't be read, or is too long. |
| `parallel_limit_exceeded` | 429 | As many requests are in flight as a limit allows. Send it again once one has ended. |

## A generation, once a vendor is involved

| Code | Status | What it means |
|---|---|---|
| `provider_not_configured` | 400 | Neither your organization nor the gateway has a key for the vendor, or the key lacks a setting the model needs beside it, such as a bucket. The message says which, and where it goes. |
| `provider_error` | 400, 502 | litegen got no result out of the vendor, or out of any on the route. The message says why, and `retryable` whether to try again. |
| `circuit_open` | 503 | The model keeps failing at its vendor, or the vendor keeps refusing the gateway's key, so litegen is leaving it alone for a moment. |
| `route_rate_limited` | 503 | Every deployment of the model's route has been sent as many requests as it may this minute. |
| `vendor_rejected` | 400, 424 | The vendor refused the request (400), or the account litegen called it on (424): the key is wrong, there is no credit left, or it may not use the model. `provider_error` holds what the vendor said. If it was a key that your organization saved, the message says so, with its last four characters, or its label on a gateway that is your organization's own: `The request ran on the key saved under Providers (…a1b2)`. On a hosted gateway, what the vendor said of the gateway's own account is for the operator, and a customer reads that the account can't be used. |
| `vendor_error` | 502, 429 | The vendor failed, or takes no more requests for now (429, with `Retry-After` where the vendor gave one). `provider_error` holds what it said. |
| `vendor_timeout` | 504 | The vendor took too long, and may still make it. With `status: processing`, the job runs on and is delivered to the generation `generation_id` names. Sent again, it may be billed twice. |
| `generation_record_failed` | 500 | The vendor took the job and litegen couldn't record it. `vendor_job_id` names it. With `status: processing` it runs on, and litegen records it as soon as its database can be written: the generation `generation_id` names has it then. Sent again, it is made and billed twice. |

## Generations and their files

| Code | Status | What it means |
|---|---|---|
| `generation_not_found`, `asset_not_found` | 404 | You have no such generation, or it has no such file. A request that failed at once made none: the `generation_id` in its answer is a line of the [request log](management-api.md#spend) (`GET /v1/logs/{id}`). A key has [its own application's](management-api.md#whose-requests-a-key-reads). |
| `log_not_found`, `artifact_not_found`, `audit_entry_not_found` | 404 | Your log has no such request or entry, or nothing more was kept of it. |
| `generation_finished` | 409 | It has ended, so there is nothing to cancel. |
| `generation_running` | 409 | It hasn't finished, so its files can't be deleted. |
| `generation_finishing` | 409 | It is too late to cancel: the result is being stored. |
| `invalid_status` | 400 | As a list's filter: nothing in it can have that status, and the message lists those there are. As a change: the only status a generation can be given is `cancelled`. |
| `files_deleted` | 410 | The file was deleted, on request or after its retention. |
| `storage_unreadable` | 502 | The store that holds the file didn't give it. Ask again. |
| `files_delete_failed` | 502 | The store didn't delete every file. Ask again. |
| `vendor_file_gone` | 410 | The vendor no longer has the file, and litegen kept no copy. |
| `vendor_file_unreachable` | 502 | The vendor's file can't be fetched now. |
| `range_not_satisfiable` | 416 | The `Range` lies outside the file. |
| `not_file_owner` | 403 | The file belongs to somebody else. |
| `invalid_link`, `link_expired`, `link_revoked` | 403 | The signed link isn't litegen's, is too old, or was made before links were last revoked. |

Uploads:

| Code | Status | What it means |
|---|---|---|
| `upload_empty` | 400 | The body is empty. |
| `upload_is_form` | 415 | The body is a form. Send the file itself. |
| `upload_unsupported_image` | 415 | The image is of a kind no model takes. |
| `upload_too_large` | 413 | The file is over the limit. |
| `upload_link_invalid`, `upload_link_expired`, `upload_already_used` | 403, 410, 409 | The upload link isn't this server's, is over 15 minutes old, or has taken its file. |
| `uploads_full` | 429 | Too many uploads are kept at once. They go after a day. |
| `uploads_unavailable` | 503 | litegen couldn't record or store the upload now. Send it again. |

`POST /v1/utils/models3d/convert`:

| Code | Status | What it means |
|---|---|---|
| `format_unsupported` | 400 | litegen doesn't read or write this format. |
| `format_mismatch` | 400 | The file isn't what `from` says, or it's a zip with no such file in it. |
| `mesh_malformed`, `mesh_empty`, `mesh_unsupported` | 422 | The file is broken, has nothing to draw, uses something litegen can't convert, passes one of the converter's limits, or takes [more memory than there is](gateway-settings.md#memory) to convert. The message says which. |
| `conversion_failed` | 500 | The converter failed on this file. |

## Signing in, and what a caller may do

| Code | Status | What it means |
|---|---|---|
| `authentication_error` | 401 | The key or the sign-in is missing, wrong, expired or revoked. |
| `sign_in_ended` | 401 | The sign-in ended while the request ran. |
| `not_authenticated` | 401 | Nobody is signed in, and the route answers a person. |
| `session_required` | 403 | An API key asked, and the route is for a signed-in person, or for the master key as well where the message says so. The key is good, and no scope would open the route. |
| `key_required` | 403 | The route answers an API key about itself, and a signed-in person asked. |
| `invalid_credentials` | 401 | The email or the password is wrong. |
| `password_login_unavailable` | 401 | The account has no password: it signs in with GitHub or Google. |
| `locked_out` | 429 | Too many wrong passwords. |
| `rate_limited` | 429 | Too many attempts from this address. |
| `sign_in_busy` | 503 | Too many people are signing in at this moment. |
| `forbidden_permission` | 403 | Your role, that of whoever your key belongs to, or the key's scopes lack the permission the message names. One that ends in `:any` is for what somebody else made or has: you may do it with your own. |
| `forbidden_scope` | 403 | The key, or the app you signed in to, wasn't given the scope this call needs. |
| `forbidden` | 403 | Not yours to do, whatever your role: another organization's, for one. |
| `no_active_org` | 403 | The caller belongs to no organization, or named none. |
| `no_active_app` | 403 | The caller's organization has no application, and a key belongs to one. The message says how to make one. |
| `org_suspended` | 403 | The gateway's operator has suspended the organization; the message says why, if they did. It reads and downloads what it has, and makes and changes nothing until they resume it. |
| `csrf_error` | 403 | The browser's request lacks its token. The dashboard sends it again by itself. |

Accounts:

| Code | Status | What it means |
|---|---|---|
| `email_taken` | 409 | An account with this address exists. Nothing was changed. |
| `invalid_email` | 400 | Not an email address. |
| `password_too_short` | 400 | The password is under the minimum. |
| `password_auth_disabled` | 403 | This deployment signs in with GitHub or Google only. |
| `owner_email_required` | 403 | Only the address the deployment names can claim the Owner's account. |
| `signup_closed` | 409 | The deployment has its first account. Others are invited. |
| `current_password_required`, `wrong_password` | 400 | A new password, and a new address, need the current password. |
| `no_password_set` | 400 | The account signs in with GitHub or Google and has no password to change, or to confirm a new address with. |
| `no_changes` | 400 | The request changes nothing. |
| `invalid_token`, `token_expired` | 400 | The reset link is wrong, used or too old. |
| `session_not_found`, `user_not_found` | 404 | No such sign-in or account. |
| `not_connected` | 404 | Your account isn't connected to this provider. |
| `last_sign_in_method` | 409 | Without it you couldn't sign in here any more, so it stays connected. |

Signing in with GitHub or Google, or connecting one to your account, ends on a page with the code in its address: `/login?error=…`,
`/invite/{token}?invite_error=…` or `/account?connect_error=…`.

| Code | What it means |
|---|---|
| `access_denied` | The person said no at GitHub or Google. |
| `sign_in_expired` | It took over ten minutes, or came back to another browser. |
| `oauth_not_configured` | The deployment has no sign-in with this provider. `POST /v1/account/connections/{provider}` answers it too, with a 404. |
| `oauth_upstream_error` | GitHub or Google didn't answer, or refused the code. |
| `no_verified_email` | The account there has no verified address. |
| `account_not_invited` | No account has this address, and here only an invitation makes one. |
| `account_inactive` | The account is deactivated. Accepting an invitation with a password answers it too, with a 400. |
| `email_password_account` | The address has an account with a password. Sign in with that, then connect the provider under **Account**. |
| `account_exists` | The address has an account that signs in with the other provider. Sign in with that, then connect this one under **Account**. |
| `email_mismatch` | The invitation, or the account to connect, has another address. Accepting an invitation while signed in answers it too, with a 403. |
| `provider_in_use` | Another account is connected to this GitHub or Google account. |
| `server_error` | A fault of litegen's own. The server's log has the cause. |

## Organizations, people and invitations

| Code | Status | What it means |
|---|---|---|
| `org_not_found`, `app_not_found`, `member_not_found`, `invitation_not_found` | 404 | No such organization, or no such thing in one of yours. |
| `not_a_member` | 404, 403 | The person to make Owner isn't a member. 403: you aren't one of the organization an app is to sign in to. |
| `invalid_name` | 400 | The name is missing or can't be used. |
| `cannot_assign_owner`, `cannot_set_owner`, `cannot_invite_owner` | 400 | An organization has one Owner, who hands it over with `transfer-owner`. |
| `cannot_change_owner_role`, `cannot_demote_owner`, `cannot_remove_owner`, `cannot_deactivate_owner`, `cannot_delete_owner` | 400 | The Owner hands the organization over first. |
| `transfer_owner_per_org` | 400 | In hosted mode each organization has its own Owner. |
| `cannot_delete_default_org`, `cannot_delete_default_app` | 409 | A single-tenant deployment runs on these. |
| `cannot_suspend_default_org` | 409 | The deployment runs on this one. |
| `changed_meanwhile` | 409 | Somebody else changed the same person at the same moment. Look again, then repeat it. |
| `user_inactive` | 400 | The person's account is deactivated. |
| `invitation_already_used`, `invitation_expired`, `invitation_revoked`, `invitation_invalid` | 400 | The invitation can't be accepted any more. |
| `invitation_accepted` | 409 | It was accepted already. Remove the member instead. |
| `password_or_oauth_required` | 400 | Accepting needs a password, or GitHub or Google. |

## Keys, limits and settings

| Code | Status | What it means |
|---|---|---|
| `key_not_found` | 404 | No such key in your organization. |
| `key_revoked` | 409 | A revoked key never works again. Make a new one. |
| `blocked_by_another` | 403 | Somebody else blocked your key, so you can't unblock it yourself. The organization's Owner or an Admin can. |
| `limited_by_another` | 403 | Somebody else set this limit of your key, so you can only tighten it yourself. The organization's Owner or an Admin can loosen it. |
| `invalid_request_error` | 400 | An unknown scope. |
| `invalid_limits` | 400 | A limit litegen can't hold to, such as 0 requests a minute. Or limits for an organization or an end user that don't say what of the budget (`max_budget_usd`, a number or `null`) while the gateway has a default one. |
| `limits_not_found`, `end_user_not_found` | 404 | No limits are set there, or the organization has no such end user. |
| `end_user_exists`, `model_exists` | 409 | There is one of that name. Change it instead. |
| `invalid_entity_type`, `invalid_group_by` | 400 | A list or a report can't be made of that. |
| `unknown_capability`, `invalid_task` | 400 | `GET /v1/models` was asked for models by something that no model can do (`supports`, `task`). The message lists what there is. |
| `invalid_webhook_url` | 400 | The key's webhook can't point there: it is no `http` or `https` address, or one this key may not reach. |
| `invalid_expires_at` | 400 | The key's expiry has passed already. |
| `model_not_in_org_pool` | 400 | The organization doesn't allow the model, so its application can't. |
| `models_required`, `unknown_model`, `invalid_mode` | 400 | The list of allowed models can't be used. `unknown_model` as a list's filter: litegen has no model by that id, and no request was for one. |
| `invalid_date`, `invalid_days`, `invalid_media_type`, `invalid_metadata_key`, `invalid_source` | 400 | A filter's value can't be used. The message says which can. |
| `invalid_key_id`, `invalid_user_id` | 400 | A list is asked for a key by its public id, or for a person by their e-mail address. It takes the `id` of either, which every row has. |
| `invalid_provider`, `provider_not_found`, `credential_not_found` | 400, 404, 404 | No such vendor, or no key stored for it. |
| `credentials_incomplete` | 400 | The vendor's or the bucket's credentials lack a field it needs, or what stands beside the vendor's key can't work: a region it doesn't have, a bucket's address nobody can read. The message says which. |
| `invalid_provider_config`, `provider_config_not_found` | 400, 404 | The vendor's settings can't be used, or none are stored. |
| `invalid_model`, `catalog_model_read_only` | 400, 409 | A model you add can't be used as it is, or the catalog has one of that name. |
| `invalid_routes`, `invalid_settings` | 400 | The model routes or the gateway's settings can't be used: a route no model has, say, or a default budget's window without its amount. The message says which. |
| `secrets_key_missing` | 400 | Storing a key needs `LITEGEN__SECRETS_KEY`. |
| `invalid_bucket`, `invalid_region`, `invalid_storage_endpoint`, `invalid_backend`, `invalid_public_url`, `invalid_role_arn`, `invalid_credential_mode`, `credentials_required`, `assume_role_failed`, `storage_not_found` | 400, 404 | Your own bucket's settings can't be used. |
| `invalid_retention`, `invalid_ttl`, `invalid_signed_links`, `invalid_owner_scope`, `invalid_keep_outputs` | 400 | An output setting's value can't be used. |
| `cache_clear_incomplete` | 503 | Redis kept its cached answers. Ask again. |

Importing vendor keys from a file:

| Code | Status | What it means |
|---|---|---|
| `key_import_disabled`, `key_file_not_allowed` | 403 | `provider_key_files` doesn't allow the file, or any. |
| `key_file_required`, `key_file_unreadable` | 400 | No file is named and several are allowed, or it can't be read. |
| `variable_not_found`, `variable_not_importable` | 400 | The file has no such variable, or it is a setting of litegen's own. |
| `unknown_provider`, `unknown_provider_field` | 400 | litegen has no such vendor, or the vendor no such field. |

## Webhooks and hooks

| Code | Status | What it means |
|---|---|---|
| `no_alert_webhook` | 400 | The gateway has no `alert_webhook_url` to send a test alert to. |
| `no_webhook_configured` | 400 | The key has no webhook to send to. |
| `delivery_not_found` | 404 | The key has no such delivery. |
| `delivery_pending` | 409 | The delivery is still being tried. |
| `redeliver_too_soon` | 429 | It was sent again a moment ago. |
| `refused_by_hook` | the hook's | A hook refused the request. `hook` names it. |
| `hook_failed` | 503 | A hook that must agree didn't answer. |

## The MCP endpoints

| Code | Status | What it means |
|---|---|---|
| `unknown_toolset` | 400 | The address asks for a set of tools that doesn't exist. |
| `invalid_token` | 401 | The app's token is wrong, expired or revoked. |
| `payload_too_large` | 413 | The message is over MCP's 16 MiB. |
| `would_clear` | 409 | The tool replaces all of what is stored, and the call leaves out something that is set. Nothing was changed. `left_out` has each with its value: send it to keep it, or `null` to clear it. |
| `reply_too_large` | 502 | The answer is larger than MCP reads (64 MiB of text, or 32 MiB of values). Ask for fewer rows (`per_page`), or call the HTTP API. |
| `request_not_found`, `request_decided` | 404, 409 | The app's sign-in request is over, or was answered. |
| `app_not_in_org`, `scope_not_grantable` | 400, 403 | The application isn't in that organization, or you can't grant the scope. |
| `not_found`, `user_id_required` | 404, 400 | No such connected app, or no person named whose apps to list. |

A message of too many values (`too_many_values`, 413) is refused as JSON-RPC does it: `error.code` is `-32600`, and the code is in `error.data.code`.

An app that signs in gets OAuth's own codes, in `"error"` ([RFC 6749](https://www.rfc-editor.org/rfc/rfc6749#section-5.2),
[7591](https://www.rfc-editor.org/rfc/rfc7591#section-3.2.2) and [8707](https://www.rfc-editor.org/rfc/rfc8707#section-2)): `invalid_request`,
`invalid_client`, `invalid_grant`, `invalid_scope`, `invalid_target`, `unauthorized_client`, `unsupported_grant_type`, `unsupported_response_type`,
`access_denied`, `server_error`, `temporarily_unavailable`, `invalid_redirect_uri` and `invalid_client_metadata`.
