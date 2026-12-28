# Stored outputs: keeping, links and access

By default litegen keeps every result it produces: images, videos, 3D meshes
and the formats it converts them to. They live in your app's own bucket (see
[Your app's own bucket](#your-apps-own-bucket)) or in litegen's store: a bucket
of its own, or, unless you give it one, its own disk. **That disk deletes each
file after 7 days while nobody sets another time**
([Retention](#retention-and-deleting)). This page covers:

- keeping nothing;
- how long kept files stay, and deleting them;
- how the URLs litegen hands out work, and revoking them;
- who can open the files.

The short version:

- **keep** outputs or not, and for how long (**retention**);
- a **mode** for how links work, and who signs them;
- an **owner scope** for which keys may open a file through litegen.

Set gateway-wide defaults in `litegen.yaml` or on the dashboard, and override
them per app. One request can keep nothing with `X-Litegen-Keep-Outputs: false`.

## Keeping nothing

`keep_outputs: false` means litegen writes no output file anywhere: not to an
app's bucket, not to litegen's store, not to the image cache, not to the
request log. You need no bucket and no disk for outputs.

- **Images** come back inline, as `b64_json`, whatever `response_format` says,
  and without a `url`. Nothing is uploaded, and the cache is bypassed
  (`X-Litegen-Cache: bypass`).
- **Video** answers carry the vendor's own link. Nothing is downloaded, and
  `media` stays empty. A model whose vendor returns the video's bytes, or a
  link only it can read (Bedrock's `s3://` output), has nothing
  to hand out: a request that keeps nothing is refused, 400
  `keep_outputs_unsupported`, before the vendor is called.
- **3D** answers carry the vendor's own files, unconverted and
  unnormalised, as assets with `kept: false`. litegen makes other formats by
  converting a file it keeps, so a request for a format the vendor doesn't
  make itself answers 400 `format_needs_keeping`, before any vendor call, and
  names the formats the vendor makes.
  - The same goes for formats the vendor makes but won't return for that
    request. Most 3D vendors make one container per job (Tripo, Rodin), so a
    request can name one of them; Meshy returns a glb and an fbx together
    (`output_formats.returned_together` in `GET /v1/models/{id}`). With
    `format_source: glb` litegen would make the fbx or usdz from the glb, so
    only the glb can be promised.
  - Nothing is downloaded. litegen checks each of the vendor's links with a
    one-byte request (a `GET` of the first byte; signed links refuse `HEAD`).
    Each asset's `size_bytes` is the size the vendor's host reports, when it
    reports one.
  - A dead link to the mesh fails the job, as a failed download does when
    litegen keeps files. So does a dead link to any other format the request
    asked for: litegen can't make it without keeping a file. A dead preview
    or texture is left out.
- **The access mode still decides how a vendor's file is handed out,** so
  keeping nothing never opens anything a mode closes:
  - `public`: the vendor's link itself;
  - `signed`: a link litegen signs, which streams the vendor's file;
  - `private`: litegen's file route, which streams it after the owner check
    and your `file_access` hook.

  In `signed` and `private` the vendor's link never leaves litegen. Once the
  vendor deletes its file (anything from an hour to weeks), litegen answers 410
  `vendor_file_gone`.
- **The generation is still recorded,** with its model, cost, status and
  request, and `metadata.keep_outputs: false`. To remove its prompt too,
  delete it (see [Retention and deleting](#retention-and-deleting)).
- **One request can keep nothing** in an app that keeps outputs: send
  `X-Litegen-Keep-Outputs: false` (SDKs: `keepOutputs: false`,
  `keep_outputs=False`). A request can keep less than its app does, never
  more: any other value is a 400 `invalid_keep_outputs_header`.
- **The decision is taken when the request arrives** and saved on the row, so
  a change of setting while a video or 3D job runs doesn't change what that
  job does.
- **Not covered by keeping nothing:**
  - A reference image you send in the request is still published for a vendor
    that takes only URLs: at an unguessable address, for an hour, and then
    deleted from litegen's store (its S3 bucket too).
  - An `Idempotency-Key` request stores its answer for the 24-hour replay,
    inline images included, since there is no file to read them from.
- **A client that hangs up** doesn't stop its request: it runs to its end
  and is charged if it succeeds. A synchronous image made while keeping
  nothing is then lost, since only the answer carried it.

## The three modes

| mode | what an answer carries | who can open the file | when to use it |
|---|---|---|---|
| `public` (default) | the URL the file was stored at | anyone holding the URL | public galleries, embeds, a CDN |
| `signed` | a link that works without credentials until it expires (1 hour by default) | anyone holding the link, until then | web and mobile apps that show results in `<img>`/`<video>` tags; handing a file to a third party |
| `private` | litegen's file route, `GET /v1/generations/{id}/assets/{index}` | only callers that pass the owner check, and your `file_access` hook if you have one | backends that fetch results with their API key; per-customer rules |

- **`public` is the default,** so a deployment that sets nothing answers
  exactly as before. For a new deployment we recommend `signed`.
- **Nobody can work a `public` address out.** Part of each file's name is made
  with a secret of your deployment, so whoever sees a generation's id, in a
  spend report or a log, doesn't know where its files are. The version of 23
  December 2026 and earlier ones gave names that follow from the id: `signed`
  or `private` closes those files on litegen's own disk. In a bucket that
  anybody can read they stay open until they are deleted.
- **Who signs a signed link** is `signed_links`:
  - `store` (default): the store that holds the file. A bucket signs its own
    (an S3 presigned GET, at most a week); litegen's local store signs with an
    HMAC over the file, the issue time and the expiry.
  - `litegen`: litegen, for every file. The link goes to
    `GET /v1/generations/{id}/assets/{index}/signed?expires=…&issued=…&signature=…`,
    which needs no credentials and serves the file from wherever it is.
  - Only litegen's own links can be revoked (see [Revoking links](#revoking-links)).
  - A file no store can sign (a vendor's file, or a bucket reached through a
    role whose session ends before the link would) always gets litegen's link.
- **The file route** needs a litegen key or a dashboard session. litegen
  streams the file from wherever it is stored, so the bucket can stay fully
  private.
- **Streaming and ranges.** A file litegen keeps (the file route, its signed
  link, and the asset route `/v1/models3d/assets/...`, whether the deployment
  stores on local disk or in its S3 bucket) is passed on as the store reads
  it, never read whole into memory, so a download costs the server a small
  buffer however large the file. These answers carry `Accept-Ranges: bytes`
  and honour one `Range: bytes=a-b`, `bytes=a-` or `bytes=-n`: 206 with
  `Content-Range`, or 416 (`range_not_satisfiable`) when the range starts
  past the end, with `Content-Range: bytes */<length>` when the length is
  known. Several ranges, or an `If-Range`, get the whole file (200). A file
  litegen didn't keep (`keep_outputs: false`) streams from the vendor whole.
  From the operator's own bucket, litegen reads with a presigned GET through
  its own HTTP client (no redirects, the environment's proxy, a stalled read
  cut off after 60 s), and refuses an object over 1 GiB, the most it keeps.
- **A small picture for a list:** `?thumbnail=true` on the file route answers a
  kept picture at most 96 pixels wide and high, to whoever may open the file:
  a JPEG of a few kilobytes, or a PNG where part of the picture is
  transparent. What has none (a clip, a mesh, a picture that is as small
  already, one litegen didn't keep) comes as it is.
- **Whatever litegen serves from its own origin** (the file route, and the
  local store's asset route) carries `X-Content-Type-Options: nosniff` and
  `Content-Security-Policy: sandbox`. A browser that opens a file, an SVG
  for instance, can't run script from it as litegen.

## Who may open a file: the owner scope

A person who holds `generation:read:any`, an Owner or an Admin, reads every
generation of their org (`GET /v1/generations/{id}`); one who holds only
`generation:read:own`, a Member or a Viewer, those they made, signed in or with a
key they own. An API key reads those of its app, as far as the person it acts for
may: a Member's key, what that Member made
([whose requests a key reads](management-api.md#whose-requests-a-key-reads)).
**Opening a generation's files** through litegen also follows the owner scope, and
so do cancelling and deleting it with a key:

| owner scope | API keys that may open a file |
|---|---|
| `key` (default) | only the key that made it |
| `app` | any key of the same app |
| `org` | any key of the same org. It reads the app's generations by their ids then, though its lists stay its own app's |

- **No key reaches past its person:** whatever the scope, a Member's key opens,
  cancels and deletes only what that Member made. Somebody else's is a 403
  `forbidden_permission`.
- **Another app's generation** is a 404 to a key, unless the scope is `org`.
- **Always allowed:** a signed-in person, who may open the files of every
  generation they may read, and the master key of a single-tenant deployment.
  A hosted one's acts in no organization, so it opens nobody's.
- **In `signed` mode** a caller outside the scope still reads the generation,
  but its URLs are the file route, which refuses it. It never holds a working
  link to a file the scope keeps from it.
- **The scope covers the file route in every mode.** In `public` mode the
  stored URL itself is open to anyone, so the scope only guards what litegen
  serves.
- **No per-end-user rule is built in.** The key is the boundary. Per-customer
  rules belong in a `file_access` hook (below).

## Setting it

Each field is decided on its own: the app's setting, else the gateway's, else
`litegen.yaml`'s.

**In `litegen.yaml`** (or `LITEGEN__STORAGE_ACCESS__MODE` and friends):

```yaml
storage_access:
  mode: signed                  # public | signed | private
  owner_scope: key              # key | app | org
  signed_url_ttl_seconds: 3600  # 60 to 604800 (a week)
  keep_outputs: true            # false keeps nothing
  retention_days: 0             # 0 to 36500; 0 keeps files until they are deleted. Unset: see below
  signed_links: store           # store | litegen
```

litegen refuses to start when `storage_access` is set but can't be read, for
example `mode: privat` or a TTL out of range. Falling back to its defaults
would hand out `public` links the operator meant to close.

| setting | `litegen.yaml` (`storage_access.`) | gateway field | app field | default |
|---|---|---|---|---|
| how links work | `mode` | `storage_access_mode` | `mode` | `public` |
| who may open a file | `owner_scope` | `storage_access_owner_scope` | `owner_scope` | `key` |
| a signed link's life | `signed_url_ttl_seconds` | `storage_access_signed_url_ttl_seconds` | `signed_url_ttl_seconds` | 3600 |
| keep outputs | `keep_outputs` | `storage_access_keep_outputs` | `keep_outputs` | `true` |
| delete kept files after (days) | `retention_days` | `storage_access_retention_days` | `retention_days` | none: a bucket keeps them until they are deleted, litegen's own disk [for 7 days](#retention-and-deleting) |
| who signs a signed link | `signed_links` | `storage_access_signed_links` | `signed_links` | `store` |

**Gateway-wide, at runtime,** on the dashboard (Gateway → Settings → Stored
files) or through the API, as the gateway admin:

```sh
curl -X PUT http://localhost:4000/v1/admin/settings \
  -H "Authorization: Bearer $MASTER_KEY" -H 'content-type: application/json' \
  -d '{"storage_access_mode": "signed", "storage_access_signed_url_ttl_seconds": 900}'
```

`PUT /v1/admin/settings` replaces the gateway settings, so send the others
you keep along with it (but for [the few that stay](gateway-settings.md#the-settings)).
`effective_storage_access` in the answer shows what
applies to apps with no setting of their own.

**Per app,** on the dashboard (Organization → Access to stored files) or
through the API, with the storage permission (org owner or admin):

```sh
curl -X PUT http://localhost:4000/v1/apps/$APP_ID/access \
  -H "Authorization: Bearer $TOKEN" -H 'content-type: application/json' \
  -d '{"mode": "private", "owner_scope": "app"}'
```

```json
{
  "app_id": "…",
  "overrides": { "mode": "private", "owner_scope": "app", "signed_url_ttl_seconds": null, "keep_outputs": null,
                 "retention_days": null, "signed_links": null },
  "effective": { "mode": "private", "owner_scope": "app", "signed_url_ttl_seconds": 900, "keep_outputs": true,
                 "retention_days": 0, "local_store_days": 7, "signed_links": "store" },
  "updated_at": "2026-11-02T16:00:00Z"
}
```

- **A field you leave out or set to `null`** follows the gateway; `{}`
  clears them all.
- **Bad values** answer 400: `invalid_mode`, `invalid_owner_scope`,
  `invalid_ttl`, `invalid_keep_outputs`, `invalid_retention` or
  `invalid_signed_links`.
- **Every change** is in the org's audit log as `app.access.update`.

## Retention and deleting

- **`retention_days`** deletes an app's kept files that many days after they
  were made; 0 keeps them until they are deleted. An app's own value, 0
  included, wins over the gateway's, and that over `litegen.yaml`'s. Whoever
  sets it, it holds in every store: a bucket, and litegen's own disk.
- **With no `retention_days` set anywhere, it depends on the store.** A bucket
  keeps files until they are deleted. **litegen's own disk keeps each for 7
  days,** then deletes it, so that a small server doesn't fill up. A start says
  so in the log, and `local_store_days` says so in the answers of
  `GET /v1/admin/settings` and `GET /v1/apps/{app_id}/access`. To keep files
  longer on that disk:
  - set a `retention_days`, 0 for until they are deleted (and watch the disk); or
  - raise what the disk does by itself: `image_storage.retention_days`, or
    `LITEGEN_ASSET_RETENTION_DAYS` (7 to 36500 days); or
  - give litegen, or the app, a bucket.
- **Every answer says until when.** `files_kept_until` is on the generation, its
  row in `GET /v1/generations`, its webhook, and every other answer about it: `GET
  /v1/images/{id}`, `/v1/videos/{id}`, `/v1/models3d/{id}`, the list of its files,
  and the answer that brings a picture in the first place. It is the time these
  days are over, whoever set them, and the first sweep after it deletes the files. Set
  another time, and the files that are there follow it, and so does what the answers
  say from then on. It is absent where files stay until somebody deletes them, where
  litegen kept none, and once they are gone. The dashboard has it under each result:
  "kept until Jan 3". Only a request sent again with its `Idempotency-Key` brings the first
  answer to the letter, with the time as it was then.
- **How the sweep works:**
  - Every replica sweeps hourly, deleting each file from the store that holds
    it: the app's bucket or litegen's. Ages are judged on the database's
    clock, so a replica whose own clock runs ahead deletes nothing early. The
    same sweep deletes the webhook log once `webhooks.log_retention_days` is
    set ([management API](management-api.md#key-webhooks)), and the request
    log and its artifacts once `logs` sets a retention
    ([runbook](RUNBOOK.md#database-growing-what-grows-and-how-to-bound-it));
    unset, both are kept for good.
    A sweep has a pass for each app with a
    retention of its own, and one with the gateway's for every other app. The
    passes take turns, 500 generations at a time, and a pass goes on while it
    deletes, for up to 10 minutes in all, so a backlog is worked off in one
    sweep. A pass whose 500 delete nothing (nothing due, or only deletes that
    fail) sits out the rest of the sweep: an app whose bucket refuses costs
    one batch a sweep, however long the other passes go on.
  - A row is marked only once its files are gone. A delete that fails puts its
    row behind the rows not yet tried, so a bucket that keeps refusing doesn't
    hold up the others: the row is tried again at the end of its pass if that
    pass is still deleting, or else by a later sweep.
  - The record stays. `files_deleted_at` and `files_deleted_reason` appear on
    the generation, `files_deleted_at` on every other answer about it (`GET
    /v1/images/{id}`, `/v1/videos/{id}`, `/v1/models3d/{id}`, the list of its
    files), and the file route answers 410 `files_deleted`. The reason
    is `retention`, or `local_store` where litegen's own disk let the files go
    for want of a retention.
  - **A file litegen can't reach isn't called deleted.** `files_left` on the
    generation says how many of its files were in none of the stores litegen
    uses now: in a bucket the app has given up, say. They stay where they
    are, and are yours to delete.
  - What the request log has of the output goes with the files: the link to
    it, or for an image that no file could be kept of, and one that an older
    version logged, up to 2 MiB of the image itself. Its `output_value` is
    cleared and its `output_kind` says `deleted`
    (`GET /v1/logs/{id}/artifact`). The prompt and params stay: delete the
    generation to remove them. It is cleared before the row is
    marked, so a failure leaves the row due for the next try. Migration 040
    clears the copies that sweeps before it left.
  - **What litegen's own disk lets go by itself** leaves the request log as it
    was: the log has [a retention of its own](RUNBOOK.md#database-growing-what-grows-and-how-to-bound-it),
    and nobody asked for it to go. A `retention_days` you set later clears what
    the log has of it too, once it is due.
  - **What no generation names goes from litegen's own disk** once it is as old
    as that disk keeps a file: what a delivery that was cut left, say. That is
    looked for at every start and then daily. A file of a generation this
    database has never heard of stays if it is from before the database's first
    generation, and the log says how many there are: litegen may have been
    started on the wrong database. Two gateways with a database each need a
    folder each (`LITEGEN_ASSET_DIR`), or one deletes what the other keeps.
- **`DELETE /v1/generations/{id}`** deletes a finished generation's kept files
  and its request (the prompt and params, on the row and in the request log),
  and keeps its billing record. It answers the generation with
  `files_deleted_at` (`files_deleted_reason: deleted`).
  - A job still running is a 409 `generation_running`: cancel it first.
  - It needs `generation:delete:own|any` for a dashboard session; an API key
    must pass the app's owner scope.
  - Files in an app's own bucket are deleted too. A vendor's own file
    (`kept: false`) is the vendor's to delete. `files_left` counts what
    litegen couldn't reach, as above.
  - The request log's entries of the cache hits it answered go too: their
    artifacts carry the same prompt and params. Their log rows (billing
    records) stay. On the dashboard, "Delete files" on a hit's trace deletes
    the generation it was served.
  - **`Idempotency-Key` replays** don't bring an image back. The key's record
    names the file, and once that is deleted the same key and request answer
    410 `files_deleted`. Only of a request that kept nothing does the record
    hold the images themselves, for a day
    ([how to be rid of those](RUNBOOK.md#a-deleted-images-copies)).
- **The image cache never serves a deleted generation**, whichever way its
  files went. A hit is checked against its generation first: once the files
  are deleted, the cached answer is dropped and the same request goes to the
  vendor ([the cache](gateway-settings.md#the-cache)). A cache hit's own
  entry in the request log names the generation it was served
  (`output_kind: "generation"`) and never holds a copy of the image.
- **A file you upload** to use as an input ([uploads](uploads.md)) is kept in
  litegen's own store for 24 hours, whatever the app's retention or
  `keep_outputs`, and is never served.
- **Deleting an org or an app** deletes its files in litegen's own store, its
  uploads too. Files in the app's own bucket are yours, so they stay.
  - The delete records each file litegen kept for its generations in the
    transaction that deletes their rows (migration 031). So once it has
    answered, the files are deleted whatever happens next: a stop, a crash or
    a store that is down only delays it.
  - The replica that deleted it starts at once, and every replica takes what
    is left every minute. A file whose delete fails is tried again after 1
    minute, then 2, 4 and so on, up to every 6 hours, until it is gone.
  - Two replicas never take the same file at once. A file deleted twice (by a
    replica that died before it could record the delete) does no harm.
  - A job still running at the delete is stopped at its vendor. One that was
    already storing its files finds its row gone when it finishes, and what
    it stored is deleted the same way. An image request still running gets
    its image, and leaves no row behind: what it kept is deleted the same way.
    No other request leaves a row (its log row, spend tags or artifact)
    either: a segmentation or a failed request still answers, a video or 3D
    job submitted at the delete is stopped at its vendor and fails with
    `generation_record_failed`, and a late image answers
    `504 vendor_timeout` with no generation to poll.
  - The delete runs to its end even if the caller hangs up (a proxy that
    times out on a large org, say). Ask again: a 404 means it went through.
  - What is still to be deleted, and why: [RUNBOOK](RUNBOOK.md#a-deleted-orgs-or-apps-files).

## When an address changes

You can put litegen behind another address (`server.public_base_url`), or a
bucket behind a CDN (`custom_public_url`), at any time. Each generation
records which store has its files and under what key, so litegen still serves,
reuses and deletes the files it kept before.

- In `public` mode an answer gives a file of litegen's own store the address
  it has today. A URL you saved earlier stays what it was: read the generation
  again for the new one.
- To move to another bucket, or from disk to a bucket, copy the files under
  their keys (`litegen/…`) before you switch. litegen looks for each one there.
- An app that changes buckets has to copy its files too. litegen can't reach
  what stays behind, and says so when they are deleted (`files_left`).

## Revoking links

- **`POST /v1/apps/{app_id}/access/revoke-links`** (storage permission)
  refuses every link litegen signed to the app's files before now, on every
  replica, at once.
- **`POST /v1/generations/{id}/revoke-links`** does the same for one
  generation (`generation:delete:own|any`, or the owner scope for a key).
- **`POST /v1/admin/revoke-links`** does it gateway-wide (the gateway admin).

Each answers `{ "revoked_at": … }` and is in the audit log. A revoked link
answers 403 `link_revoked`. Read the generation again for a fresh link.
`GET /v1/apps/{id}/access` shows `links_revoked_at`, the latest of the app's
and the gateway's.

**What can't be revoked:** a bucket's own presigned link (`signed_links:
store` on a bucket) works until it expires. Set `signed_links: litegen` to
make every signed link revocable, or keep the TTL short. Deleting a
generation deletes its files, which ends every link to them.

## Your app's own bucket

An app's bucket holds its files instead of litegen's store. It can be any that
speaks S3: AWS, MinIO, Cloudflare R2, DigitalOcean Spaces. Set it on the
dashboard (Organization → Storage), or with `PUT /v1/apps/{app_id}/storage`:

| Field | |
|---|---|
| `bucket_name` | required |
| `region`, `endpoint_url` | where it is; the address for anything but AWS |
| `access_key_id`, `secret_access_key` | a key pair, both or neither. `GET` never shows them. Left out, the stored pair stays |
| `credential_mode`, `role_arn` | a role instead of a key pair (below) |
| `path_prefix` | the folder in the bucket |
| `custom_public_url` | the address files are handed out at, a CDN's say |
| `fallback_to_litegen_store` | whether litegen's own store takes the files while the bucket can't be reached (below) |

`GET` on the same path shows what is set, and `DELETE` goes back to the gateway's
store: its own bucket if it has one, else its disk. The key pair is stored
encrypted, which takes `LITEGEN__SECRETS_KEY`. litegen reaches the bucket in one
of two ways:

- **`credential_mode: access_key`** (default): an access key pair, stored
  encrypted.
- **`credential_mode: assume_role`** with `role_arn`: a cross-account IAM role
  in your AWS account, which litegen assumes with an external ID it assigns
  to the app. This is AWS's pattern for a third party.
  - `GET /v1/apps/{app_id}/storage` shows the app's `external_id`, even before
    a role is saved, and `litegen_principal_arn`, the principal to trust.
  - In the role's trust policy, allow `sts:AssumeRole` for that principal on
    the condition `sts:ExternalId` equals the app's external ID.
  - Grant the role `s3:PutObject`, `s3:GetObject` and `s3:DeleteObject` on
    the bucket.
  - litegen assumes the role when you save, and answers 400
    `assume_role_failed` with STS's reason if it can't. A role ARN that isn't
    one is a 400 `invalid_role_arn`.
  - Sessions last an hour and are renewed five minutes before they end. A
    presigned link can't outlive the session that signed it, so a signed link
    longer than the session left is litegen's own.
  - An answer waits two seconds at most for the session that signs its links. If
    AWS hasn't handed it out by then, or refuses the role, litegen signs them
    itself, and asks AWS again for links a minute later. Reading a file, keeping
    one and saving the role ask at once.
  - **litegen's own AWS identity** comes from `aws` in `litegen.yaml`
    (`access_key_id`, `secret_access_key`, `session_token`, `region`,
    `sts_endpoint`, and `principal_arn` to show customers), or else the
    standard chain (environment, the `default` profile, web identity, container
    or instance metadata).
  - **The external ID is derived from `LITEGEN__SECRETS_KEY`,** so rotating
    that key changes every app's external ID. Update the trust policies when
    you do.
- **Each file lies in a folder named by its generation's id:**
  `{path_prefix}/{id}/image_0.png`, `…/video.mp4`, `…/model.glb`. Without a
  `path_prefix`, images go under `litegen/images`, videos under
  `litegen/video` and 3D files under `litegen/3d`.
- **`fallback_to_litegen_store`** (default `true`) says what happens while the
  bucket can't be reached (a revoked key, a role that no longer trusts
  litegen):
  - `true`: litegen's own store keeps the files meanwhile.
  - `false`: nothing reaches litegen's store. An image's history copy is
    skipped (the caller still has the image), and a video or 3D job waits for
    the bucket: retried, then failed at the 2-hour maximum age, refunded and
    webhooked.

## What changes in the answers

URLs are turned into the app's mode **when litegen answers**, not when it
stores. Rows keep the stored URL; signed links are fresh on every read. A
change of mode therefore applies to files made before it. Every place a
stored URL leaves litegen follows the mode:

- `POST /v1/images/generations`: `data[].url`, when images go to an S3 image
  store. Inline `b64_json` images are the caller's already.
- `GET /v1/images/{id}`: `data[].url`.
- `GET /v1/videos/{id}`: `video_url`.
- `POST /v1/models3d/generations` and `GET /v1/models3d/{id}`: `assets[].url`.
- `GET /v1/generations` and `GET /v1/generations/{id}`: `result_url` and
  `metadata.assets[].url`.
- `GET /v1/generations/{id}/assets`: `data[].url`.
- `GET /v1/logs/{id}/artifact`: `output_value`. An image that the log holds
  itself (no file of it could be kept, or an older version logged it) goes out
  only inside the owner scope under `signed` or `private`: a key outside it
  gets the file route (which refuses it), or no value when nothing was kept.
- **Webhooks:** the key's own webhook gets the links that key may use.

A signed link comes with **when it stops working**: `expires_at` beside each
asset's `url`, and `video_url_expires_at` beside a video's. A generation's
`result_url` and a request log's `output_value` are links to the same files,
made in the same answer: they last as long. Read the generation again for a
fresh link.

## Keep the bucket private

`signed` and `private` protect nothing if the bucket itself serves files to
anyone. On your bucket:

- **Turn on S3 Block Public Access,** or its equivalent on R2, Spaces or
  MinIO. litegen's keys still read and write through the API.
- **Signed links go to the bucket's own endpoint,** never to
  `custom_public_url`: a CDN in front of the bucket can't check an S3
  signature.
- **litegen's local store enforces the mode itself.** In `signed` mode its
  asset route serves only valid, unexpired links. In `private` mode it
  serves nothing, and the file route is the only way in.

## Per-customer rules: the `file_access` hook

When your app serves many customers through one litegen key, the key is no
boundary between them. A `file_access` hook is. It runs on the file route
after litegen's owner check, sees the file (and the end user it was made
for) and the caller, and can refuse. It can never open a file litegen would
refuse. It runs too when a request names a stored generation as an input
(`reference_images`, `source_video` or `source_model` of type `generation`),
for the file the job would read, so a customer can't feed another
customer's file into their own job ([docs/hooks.md](hooks.md)).

Name the end user on every generation request with `x-litegen-end-user`. A
custom-auth `pre_call` hook can set it for you. Then compare on the way out:

<!-- example: examples/hooks/file_access_end_user.py -->
```python
"""Each of your customers opens only the files made for them.

litegen records who a generation was for (`x-litegen-end-user`, set here by
custom_auth.py) and passes it to `file_access` as file["created_by"]["end_user"];
whoever is asking now is caller["end_user"]. The hook runs on litegen's file
route, after litegen's own owner check, so it can only refuse. A file made for
no one in particular (no end user recorded) is left to that owner check.

    storage_access:
      mode: private
    hooks:
      - path: hooks/custom_auth.py
      - path: hooks/file_access_end_user.py
"""


def file_access(request, file, caller):
    made_for = file["created_by"].get("end_user")
    if made_for is not None and made_for != caller.get("end_user"):
        return False  # 403
    return None
```

[docs/hooks.md](hooks.md) has the whole contract: return nothing or `true`
to serve; `false`, a string or a raised status to refuse. A failing hook
refuses with 503 unless `on_error: allow`. The same example in Node is
there too.

A signed link is handed to any caller in the owner scope without asking the
hook, so per-customer rules need `private` mode. Browsers fetch private
files with credentials: a session cookie, or your custom auth's cookie
through `pre_call` (see the cookie example in docs/hooks.md).

## Good to know

- **Links already handed out:**
  - A bucket's own presigned link can't be revoked; it works until it
    expires. litegen's own links can be (see [Revoking links](#revoking-links)).
  - litegen's local store's signed links stop the moment the app goes `private`.
  - A CDN that cached a `public` file keeps serving it. litegen marks public
    files cacheable for a year.
- **litegen's own signed links work on every replica and survive a restart.**
  With `LITEGEN__SECRETS_KEY` set, links are signed with a key made from it, and
  that key wins. (A value that isn't base64 for exactly 32 bytes is ignored for
  links, with a startup warning.) Without it, litegen generates one key the
  first time it starts and stores it in the database's `server_secrets` table.
  Every replica reads that key back. Anyone who can read the database can then
  forge file links, but database access already exposes the files' metadata and
  URLs. If the database answers with an error when a replica reads the key at
  startup, litegen tries again for about 8 seconds. If it still can't read the
  key, or the stored value is damaged, the replica refuses to start and says
  why: a key of its own would sign links that no other replica, and no
  restart, accepts. Fix the database, or set `LITEGEN__SECRETS_KEY`. For a
  damaged value, delete the `link_signing_key` row of `server_secrets`; links
  already handed out then stop verifying.
- **Idempotent replays** (`Idempotency-Key`) return the first answer, links
  and all. Read the generation for fresh links.
- **The dashboard** shows a private app's files through its own session, so
  previews keep working in every mode.
- **A finished video is kept once, and never held in memory.** The client's
  poll and the poller (on any replica) claim the right to keep it before any of
  it is downloaded. A poll without the claim answers `processing` once more,
  and the next one reads the kept video. The keeper streams a video named by a
  link to a spool file, hashing it as it arrives, reads its length, frame rate
  and size from the file, and hands the file to the store: a rename for the
  local store, one presigned PUT with its length for a bucket.
  - **Where it waits:** `<local_dir>/litegen/.spool`, in S3 mode too (in the
    Docker image, the `/app/data` volume). litegen checks at startup that it can
    write there; if it can't, it logs a warning and uses the system temp dir
    (`TMPDIR`). A video in flight takes disk, up to 1 GiB each, never RAM. A
    spool file is removed when its video is kept or fails; what a crash leaves
    is removed within the hour once it is three hours old. A failure to write the
    spool (a full disk) is passing: the next poll tries again.
  - **How many at once:** each replica keeps up to 8 videos and late images at
    a time, at most 6 of one org's; the rest wait their turn. Bedrock leaves a
    video in a bucket that only the key can read, so litegen fetches it with
    that, into the same spool and with the same limit of 1 GiB.
  - **Into a bucket:** a kept video goes in with one presigned PUT through
    litegen's own HTTP client, into the operator's bucket and a
    tenant's alike; so does every other file litegen keeps there (3D files,
    images). Such an upload goes on while it keeps moving. One that stops
    moving for 60 s (the bucket takes nothing more, or hasn't answered 60 s
    after the last byte) is cut off, and the next poll tries again. An image
    that a generation call answers with goes out inline then.
  - **How long it may take:** 20 minutes for the whole of it, the download
    and the upload together, and as long for all the files of a 3D job. What
    takes longer is stopped and tried again at a later poll. So the largest
    video, 1 GiB, needs a bucket that takes about 1 MB a second.
  - **The claim** is renewed every minute for as long as the keep runs. If the
    replica dies, another takes the video over 3 minutes later.

## Not covered yet

- A video behind the vendor's own key (Bedrock's) is kept, but an app that
  keeps nothing has no link to hand out for it, so it is refused one.
- Retention per end user, and object lock or legal hold.
