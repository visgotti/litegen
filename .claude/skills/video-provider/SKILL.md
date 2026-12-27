---
name: video-provider
description: Implement or update video generation for a litegen provider. Use it whenever the task touches the video family, such as adding a video vendor, adding video support to a vendor litegen already has for images or 3D, adding, updating, re-pricing or retiring a video model in models/*.yaml, acting on a /model-drift decision for a video model, or fixing an adapter in litegen-core/src/providers/video/ (submit, polling, durations, keyframes, status mapping). Use it even when the request only names a vendor or model ("add Veo 4", "Kling 3 has new durations", "support Hailuo 3"). It covers the VideoProvider adapter, stateless polling, the catalog row, auth and dashboard credentials, registry wiring, tests, live verification and drift hooks, and hands off to image-provider or model3d-provider when the vendor does more than video.
---

# Video providers

**Read `.claude/skills/provider-standards/SKILL.md` first.** It holds the rules
every provider shares: auth and credentials, `api_base`, vendor-doc
citations, pricing, retries, tests and drift hooks. This skill adds what is
specific to video. If the same vendor does, or will do, images or 3D, also
read [Vendors with more than one family](#vendors-with-more-than-one-family).

## Pick your path

| You're asked to | Path |
|---|---|
| Add a video model for a vendor litegen already serves video for | [A](#a-model-on-an-existing-video-adapter) |
| Update a carried video model (durations, resolutions, price…) | `provider-standards/references/touchpoints.md` section B, plus [Writing the adapter](#writing-the-adapter) if the request shape changes |
| Retire or rename a video model | `provider-standards/references/touchpoints.md` section C |
| Add video generation for a vendor litegen has for images or 3D | [B](#b-video-for-a-vendor-litegen-already-has) |
| Add a vendor litegen doesn't have yet | [C](#c-a-new-video-vendor) |
| Fix a video adapter | Write the failing wiremock or conformance test first, then fix the adapter, then work through [Done](#done) |

## How video generation works here

- **The contract is asynchronous** (`litegen-core/src/providers/mod.rs`):
  - `VideoProvider::generate(model, base, extras, materialized)` submits the
    job and returns a `VideoGenerationHandle { provider_job_id, provider,
    model }`.
  - `poll_status(handle)` returns `VideoGenerationPollResult { status,
    progress, video_url, video_data, content_type, error, metadata }`.
- **`generate()` only submits.** It runs under the router's 120 s attempt
  timeout and up to two retries. A retry is a new, billed vendor job, so
  return as soon as the vendor accepts the job. A vendor whose only API
  blocks until the video is done doesn't fit this contract (the Gemini Omni
  deferral explains why). Raise it with the user instead of working around
  it.
- **Two observers poll the same job.**
  - Client polls go through `ProxyRouter::get_video_status_claimed`, using
    the instance that submitted the job (`VideoJob.provider`: an org's own
    key when it brought one). A job no longer in memory (after a restart,
    once this replica's poller has ended it, or when a later submit finds it
    over 3 h old) is answered from the row.
  - The background poller (`proxy/poller/`) uses a fresh instance built
    with the org's BYO credential. It rebuilds the handle from the DB row,
    which keeps **only `provider_job_id`, `provider` and `model`**, and it
    may run after a restart.
- **The output is kept.** The poll that sees a video finish keeps it
  (`rehost_video`, `proxy/router/rehost.rs`): your `video_data`, the file you
  downloaded, when there is one, otherwise one download of `video_url`, without credentials, from a
  public http(s) URL. Only one observer keeps it, the one that takes the
  row's delivery claim (`poll_video_claimed`); the other reports the job
  still processing. The customer gets litegen's copy, never your URL. A
  video finished with neither a file nor such a URL fails at once (refunded,
  with its webhook); a copy that fails for a passing reason is retried.
  A generation that keeps nothing (`keep_outputs: false`) hands out your
  `video_url` instead, in the app's access mode, so **return a public
  http(s) `video_url`**, even with `video_data`. A vendor whose video comes
  only behind its key says so: `hands_out_links` returns
  false, and core refuses a keep-nothing request (400
  `keep_outputs_unsupported`) before the vendor runs.
- **Inputs.**
  - `base`: prompt, `negative_prompt`, `seed`, `extra`.
  - `extras: VideoExtras`: `duration_seconds` (always set: the caller's
    value, or the row's `default`, or 5.0), `aspect_ratio`, `resolution`,
    `fps`, `extra`.
  - `materialized.refs`: `(role, form)` pairs.
- **Vendor flows you'll meet:**
  - REST task APIs: submit, then `GET /tasks/{id}` (Vidu, Runway, Kling,
    PixVerse, MiniMax, Luma, ByteDance).
  - Queues: submit, then status, then result (fal).
  - Async invoke with output to the customer's S3 (Luma Ray 2 on Bedrock).
  - RPC actions with TC3 signing (Tencent Hunyuan `Submit…Job` /
    `Describe…Job`).

## A. Model on an existing video adapter

1. Read the vendor's API page, request schema and pricing for this model,
   and note the dates. List every endpoint the model can be routed to:
   text-to-video, image-to-video, start-end frames and reference-to-video.
2. Write the conformance facts first (`catalog_conformance.rs`): the
   duration bounds, resolution and ratio enums *valid for every advertised
   mode*, the prompt limit, the required roles, and the capabilities the
   model must not claim. Watch them fail.
3. Add the row to `models/<p>.yaml`, starting from the template in
   `references/adapter-template.md`. Declare a `duration_seconds` `default`,
   which is mandatory when the minimum is above 5 s.
4. In `providers/video/<p>.rs`, add the resolution arm with its `@see`
   triplet, and gate every field that differs per model or endpoint. If the
   vendor accepts only discrete durations, add or extend the snapping or
   rejection and test it.
5. Map the id in `scripts/model-drift/providers/<p>.mjs` to **every** vendor
   id the adapter sends for it, as an array when there is more than one
   endpoint, and make sure each endpoint's schema is snapshotted.
6. Run the checks in [Done](#done).

## B. Video for a vendor litegen already has

Here the vendor is already integrated for images or 3D, and you're adding
the video family.

1. Read the vendor's existing adapter(s) and YAML. Reuse its provider name,
   `AuthSpec`, credential handling, `api_base` default (when one host serves
   both families) and env vars. Add no new provider name or env var.
2. Create `providers/video/<p>.rs` and add `pub mod <p>;` to
   `providers/video/mod.rs`. Import the vendor's shared `pub(crate)`
   helpers, as `video/bytedance.rs` imports `image::bytedance::ark_model_id`
   and `video/leonardo.rs` imports `image::leonardo::upload_init_image`. If a
   helper you need is private to the image adapter, make it `pub(crate)`
   there; don't copy it.
3. In `proxy/registry.rs`, add the import, an arm in `build_video_provider`,
   and the name in `VIDEO_PROVIDERS`. The dashboard's credential form gains
   "video" with no UI change.
4. Add the video rows to the vendor's `models/<p>.yaml` in a video section.
   Keep ids distinct from the image rows; prefix them (`<p>/video-…`) if the
   vendor reuses model names, as Kling does.
5. Test that the vendor's stored dashboard credential configures the new
   adapter:
   `registry.video_provider_for_request("<p>", Some(ProviderCredentials::from_json(&json!({"api_keys":[{"key":"k"}]})))).await`
   must return an instance that is configured.
6. Do everything in path A for each model, then wire the rest from
   `provider-standards/references/touchpoints.md` section D: the drift
   sources for the video endpoints, the landing flags and syncs, the README
   and a live test.

## C. A new video vendor

1. Confirm the vendor has a self-serve, first-party API, how its keys are
   issued, and its auth scheme. If the scheme isn't covered in
   `provider-standards/references/auth-and-credentials.md`, it needs a new
   `AuthSpec` variant with its own tests.
2. Check how the result is delivered **before** you write anything. It might
   be a public CDN URL, a URL that expires, a URL that needs auth, bytes
   inline, or a write to the customer's bucket. Anything other than a
   long-lived public URL hits the re-hosting gap (known-gaps.md), so tell
   the user before you build.
3. Build the adapter from `references/adapter-template.md`, with its tests
   written first.
4. Wire everything in `provider-standards/references/touchpoints.md`
   sections D and E.
5. If the vendor also does images or 3D, agree the scope with the user, and
   build the video half so the other halves can reuse it.

## Writing the adapter

The full skeleton is in `references/adapter-template.md`. What follows is
specific to video.

**Submit**

- **Choose the endpoint from the refs, explicitly.** Vidu's ladder is a good
  model:
  - a `reference` role → reference-to-video;
  - a `last_frame` plus a start image → start-end;
  - any image → image-to-video;
  - otherwise text-to-video, but only if the row advertises `text_to_video`.
    If it doesn't, return `InvalidRequest` naming the role to attach. If
    text-to-video needs the prompt and image-to-video doesn't, the row says
    `prompt: { required: false, required_for_text_to_video: true }`, so the
    validator refuses a text-to-video request with an empty prompt before
    anything is quoted or reserved; keep the adapter's refusal as a
    backstop (Runway's `t2v_needs_prompt`).
  - If the vendor ends a clip on a last frame only after a first one,
    refuse a `last_frame` sent alone, and set `needs_first_frame: true` on
    the row's `last_frame` role: the validator then refuses that request
    with `ref_role_required` before anything is quoted or reserved, and
    the adapter's refusal stays as a backstop. Don't set it where the
    vendor takes a last frame alone (Luma, MiniMax).
  - If the vendor takes reference images only beside a start frame (on
    image-to-video only, as Runway's Kling O3), refuse references sent
    without one, and set `needs_first_frame: true` on the row's
    `reference` role: the validator refuses that request the same way.
  - If the vendor takes frames or reference images but never both in one
    request (Vidu), refuse the mix, and list the roles in the `reference`
    role's `not_with` (`[first_frame, last_frame]`): the validator then
    refuses the mix with `ref_role_conflict` in either mode, before
    anything is quoted or reserved, and the adapter's refusal stays as a
    backstop.
- **Order positional images yourself.** If the vendor reads an array by
  position (start, then end), sort by role rather than trusting the order
  the caller sent.
- **Duration.**
  - Send the vendor's type and spelling: Luma `"5s"`, Kling on fal a numeric
    string, Runway an integer.
  - If the vendor takes discrete values ("5 or 10", "4, 6 or 8"), list them
    as the param's `values`: the validator refuses the rest. Never snap
    (L13). A length that depends on another field or on the endpoint
    (vidu2.0's 8 s at 720p only) is a refusal the catalog can't say (below).
- **Refusals the catalog can't say** (a vendor rule across two fields, such
  as "native audio only at 1080p" or "a loop can't end on a last frame", or
  of the endpoint the images choose) go in `VideoProvider::preflight`, which
  reads only the request (params, prompt, the roles of its images, a
  keyframe's `time_s`). The quote and the generation run it before anything
  is quoted or reserved and answer 400 `request_unsupported` in its words.
  - `generate` asks it first, and the body builders refuse nothing
    (tokenhub.rs, kling.rs, luma.rs, pixverse.rs, hunyuan.rs).
  - When the endpoint hangs on the images, write one function that picks it
    by their roles and refuses what that endpoint doesn't take, and have the
    preflight and the submit both call it: vidu.rs `endpoint`, fal.rs
    `route`, ideogram.rs `mode`. Two copies drift.
  - Only a rule that needs the image's bytes (its type, its size) stays at
    submit. `a_direct_video_adapter_refuses_at_submit_only_what_its_preflight_refuses`
    (catalog_conformance.rs) sends every row's requests to every direct
    adapter and fails on a submit refusal the preflight doesn't give; list a
    new rule in its `DIRECT_VIDEO_RULES`.
  - Don't send `duration` to an endpoint whose schema has no such field
    (`Length::Fixed` in video/fal/models.rs).
- **Resolution, ratio and fps.**
  - Map each value to the vendor's preset names (Leonardo `RESOLUTION_720`).
  - If no value was requested, send the row's declared default
    (`extras.resolution.as_deref().or(model.string_default("resolution"))`,
    as Kling, ByteDance and fal do): that is what the request is priced at,
    never a default the vendor picks for itself. It must be valid for the
    specific model (Leonardo's Kling models take only `RESOLUTION_1080`).
  - Never derive a value outside the vendor's enum.
- **Audio, camera and loop** are params of litegen's own (`audio`, `camera`
  and `loop` in `VideoExtras`): a row whose endpoint has the switch declares
  it, and the adapter sends the vendor's field for it. Any other switch goes
  through `extra`, allowlisted only on rows whose endpoint schema has it.
- **Vendor callbacks and webhooks.** litegen fires its own webhooks from the
  poller. Don't configure a vendor callback URL as a substitute, and never
  let a caller set one through `extra`: the loader refuses a callback or
  webhook key in `extra_allowlist`, and `providers::extra_fields` never
  sends one (`capabilities::gateway_owned_extra`).
- **Return as soon as the vendor accepts.** Check that the response carries
  the job id before you return a handle (`vendor_call::job_id`). An answer
  without one is `ProviderError::Lost`, with the body attached.

**The handle: make polling stateless**

- Put into `provider_job_id` everything `poll_status` needs, because the
  poller has nothing else:
  - the plain task id, when the poll URL depends only on it (`vidu`,
    `pixverse`);
  - `{kind}/{task_id}`, when the poll path differs by endpoint (Kling's
    legacy design did this; its current API polls one `GET /tasks`, so its
    handle is the plain id and the old form is still read for jobs in flight);
  - a JSON object, when you need the endpoint and the vendor's status or
    result URLs (`fal`: `{"request_id", "endpoint", "status_url",
    "response_url"}`).
- If the poll URL comes from the vendor, store it in the handle and use it
  as given. Send your key to it only if its host is the vendor's API host or
  the `api_base` host; otherwise fall back to the documented path built from
  `api_base()`. Build every fallback from `api_base()`, as `queue_urls` in
  `video/fal.rs` does.
- Never use `self` state or caches to poll. The instance that polls may not
  be the one that submitted.

**Poll**

- Ask through `vendor_call::send(request, "Acme", Call::Free)` and read the
  answer with `.json()`. It turns an HTTP 4xx into a terminal error, and a
  5xx, a 408, a 429, an answer that breaks off or a web page into a retryable
  one: none of those says anything about the job. Without it, a revoked key or
  a purged job reads as "still processing" forever.
- **Map every documented state.**
  - Success maps to `Completed`, *only when you have a URL*. If the vendor
    reports success but you can't find one, return `Failed` with the body,
    because the poller would otherwise store a completed row with no
    result.
  - Failed, cancelled, expired and moderated map to `Failed`, with the
    vendor's reason in `error`. Runway's `CANCELLED` once polled until the
    timeout.
  - Queued and running map to `Pending` and `Processing`: list each one
    the vendor documents, with its `@see`.
  - Any other state, or none, returns `Ok(super::unknown_state("<p>",
    state))`: `Failed`, with the state named in `error`, through the normal
    terminal path that fires the webhook. Never a catch-all `Processing`:
    such a job polled until the reaper's 2 h maximum age.
    `every_video_and_3d_poll_fails_an_undocumented_state`
    (`proxy/config_conformance.rs`) holds every adapter to this; add
    your vendor's answer shape and in-progress states to its `state_answer`.
- **Report progress honestly.** Use the vendor's percentage when it gives
  one, a fixed mid value otherwise, and 100 on completion.
- **The output URL** has to be fetchable without vendor credentials, and
  should stay alive long enough to download. When it isn't, download the
  video in the poll (with the key, only from the vendor's API host)
  and return `video_data`, as Bedrock's adapter does for the clip in its
  bucket; then `hands_out_links` is false. Set `content_type`
  (usually `video/mp4`). `vendor_call::ask_for_file(request, "Acme")` and
  `clip_within(answer, "Acme", MAX_VIDEO_BYTES, &gate.spool_dir())` do the
  download, to disk and never into memory: it stops at 1 GiB, and an error says
  whether to ask again. A redirect to another host is not followed: fetch what
  it names without the key.
- **An adapter that downloads in its poll asks the delivery gate first.**
  Put the poll's body in `poll_status_gated(handle, gate: &dyn FetchGate)`,
  and have `poll_status` call it with `&crate::providers::AlwaysFetch`. Call
  `gate.ask()` once, after the vendor says the video is ready and before the
  download. On `Fetch::StandAside`, download nothing and return
  `super::standing_aside()`. Bedrock's does this, with the test
  `a_gate_that_says_stand_aside_downloads_nothing`. An adapter that returns
  a link keeps the trait's default, which never asks: the caller claims
  after the poll, before it downloads the link.
- **Return vendor verdicts as `Ok(Failed)`, never as `Err`.** A terminal
  `Ok` result goes through the poller's normal tail with the vendor's
  reason. Its `error` is a `Failure` (`providers/failure.rs`), which says who
  has said that nothing was made: `Failure::by_vendor(words)` is the vendor's
  own word, and `"words".into()` is everything else (a success that names no
  clip, a lost result, a withheld one or a cancelled job, unless the vendor's
  pages say that it doesn't bill those). The caller pays for neither, but the
  second counts against what the gateway's operator lets the organization use,
  since the vendor may bill it. A retryable `Err` leaves the row in flight for the next tick. A
  non-retryable `Err` makes the poller *reap* the row: failed, refunded and
  webhooked, with the poll error as its only reason. Use it only when the
  job's state can never be learned: a 404 on the status call, or a malformed
  handle. (After a 401 the poller waits: it sees that the key is the trouble.)
- **A cancelled job may be looked at once more.** After a cancel that the
  adapter answers with `AlreadyFinished` or `Unsupported`, litegen polls once,
  with a gate that stands aside, to hear whether the job had failed and what the
  vendor bills of it. So `poll_status_gated` downloads nothing then.

## The catalog row

A full annotated template is in `references/adapter-template.md`. The parts
specific to video:

- **`capabilities`**: `text_to_video` and `image_to_video`, exactly the modes
  the adapter routes. A model that only does image-to-video declares just
  `image_to_video` and makes `first_frame` `required: true, min_count: 1`.
- **Roles**: `first_frame` and `last_frame`. Use these exact names, because
  they set `supports_first_frame` and `supports_last_frame` in
  `GET /v1/models`; don't use `init`. Add `reference` for
  reference-to-video and `subject` for a subject reference.
- **One list serves every mode.** The `aspect_ratio`, `resolution` and
  duration range must be valid on every endpoint the row can reach.
  MiniMax and Runway have conformance tests for exactly this. If the modes
  differ too much, split the model into two rows.
- **A frame that sets the shape.** When the vendor takes no ratio with a
  `first_frame`, `last_frame` or `init` image, declare `frames_set_shape` on
  `aspect_ratio`: `without_references` when a `reference` image beside the
  frame reaches a mode that takes a ratio (or the vendor refuses the mix),
  `always` when it changes nothing. The validator then refuses the ratio
  with such a frame when `strict`, and drops and names it otherwise, rather
  than your adapter leaving it out unreported. Add the row to
  `every_row_whose_frames_set_the_shape_declares_it` in
  `catalog_conformance.rs`, which lists every such row.
- **`duration_seconds`** is `float` (most vendors) or `int` (Runway). Declare
  `min`, `max` and a `default`.
- **An operation on a clip** (`task: extend | retake | video_edit`) takes
  `source_video` (`formats`, `min_duration_s`, `max_duration_s`, and on an
  extend `extend_output`). litegen reads and measures the clip before anything
  is reserved, and hands the adapter `extras.source`:
  - Send **those bytes** (a data URI, or the vendor's own upload), never the
    caller's URL. A price that follows the clip is worked out from the copy
    litegen measured, and a URL could serve a longer one the second time.
  - A vendor that bills the clip it is given: `add_per_item_usd` ×
    `source_seconds`. A row with no `duration_seconds` makes a clip as long as
    its source, so its `per_second_usd` reads the source's length. Either
    makes the quote read the clip (`pricing::priced_by_source`).
  - `base_cost_usd` is then the price of a 5 s source at 854×480. Hold the row
    to the vendor's own worked example in
    `an_operation_billed_by_its_clip_costs_what_the_vendors_example_says`.
  - When a vendor doesn't say how long the result is, or bills seconds it
    doesn't name, it can't be quoted: don't carry it.
- **Price**: `base_cost_usd` is per second × the default duration at the
  default resolution. Show the arithmetic, and give each variant the vendor
  prices differently (1080p, another length, audio) its rule in
  `variable_pricing`: litegen charges by them.

## Tests

Write these in the adapter's `#[cfg(test)] mod tests`, using the idioms in
`provider-standards/references/testing.md`:

- [ ] **Submit, for each endpoint the row can reach** (text-to-video,
      image-to-video, start-end, reference): the path, the auth header
      (from a pooled key in one test), every body field name, type and value
      (duration's type included), and the handle's `provider_job_id`.
- [ ] **Endpoint choice from roles**, including a refusal: a text-only
      request to an image-to-video-only row returns `InvalidRequest` with no
      HTTP call. Mount nothing and assert zero received requests.
- [ ] **Positional ordering** of start and end frames when the vendor reads
      by position.
- [ ] **Duration snapping or rejection** across in-range values that aren't
      allowed.
- [ ] **Fields an endpoint lacks** are absent, with the input set.
- [ ] **Every documented status** maps correctly: success with a URL,
      success without a URL (→ `Failed`), failed with its reason, cancelled
      or expired (→ `Failed`), queued and running.
- [ ] **A poll HTTP 401 or 404** is non-retryable, a 5xx is retryable, and an
      HTML body is an error.
- [ ] **A handle round trip**: a handle rebuilt from `provider_job_id` alone
      polls correctly. Construct `VideoGenerationHandle` by hand, the way
      the poller does.
- [ ] **Resolution ↔ catalog**: every `media_type: video` row for the
      provider resolves (iterate the catalog).
- [ ] **Conformance facts** for each enum, bound and required role.
- [ ] **A live test** `live_<p>_video` using `drive_video`. Then fetch the
      returned URL *without credentials* and check it serves `video/*`.

## Vendors with more than one family

Most vendors serve several families, and the customer's one dashboard key
has to work for all of them.

- **The vendor already has images or 3D in litegen.** Follow path B. If
  you're also changing the image half, do that half with the
  `image-provider` skill, and the 3D half with `model3d-provider`. Don't
  improvise a family's adapter from this skill.
- **The vendor will get images or 3D later.** Build for it now:
  - put vendor-shared logic (id translation, upload helpers, error-envelope
    parsing, host or region selection) in `pub(crate)` functions;
  - pick video ids that won't collide with future image ids;
  - keep one drift definition per vendor;
  - name the planned family in the YAML header comment and in your report,
    so whoever builds it starts from `image-provider` path B.
- **Keep the halves consistent.** Use the same `AuthSpec`, the same
  `api_base` default and meaning, the same credential, env var and error
  parsing. Match the standard, not the sibling, and report any mismatch
  you leave in place.

## Done

- [ ] Everything under "Before you report" in
      `provider-standards/references/testing.md`.
- [ ] The touch points for your change, checked against
      `provider-standards/references/touchpoints.md` (whichever of sections
      A–E applies).
- [ ] A report in the shape given under Finish in provider-standards. Say
      whether the background poller (not just client polls) drove a job to
      completion, and whether the URL was fetched without credentials.
