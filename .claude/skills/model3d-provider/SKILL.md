---
name: model3d-provider
description: Implement or update 3D mesh generation (the model3d family) for a litegen provider. Use it whenever the task touches 3D, such as adding a 3D vendor (Meshy, Tripo, Hyper3D Rodin, Stability SF3D/SPAR3D, Tencent Hunyuan3D, or the 3D endpoints of fal, Replicate and other aggregators), adding, updating, re-pricing or retiring a model3d row in models/*.yaml, output formats (glb, obj, stl, ply, fbx, usdz), textures and PBR, image-to-3D or multiview inputs, or fixing litegen-core/src/providers/model3d/. Use it even when the request only names a vendor or model ("add Meshy 6", "TRELLIS 2 on fal", "Rodin Gen-2.5"). It covers the Model3dProvider adapter (submit, stage_context, polls that return downloaded bytes), the output_formats promise and local conversion, the catalog row, auth and dashboard credentials, registry wiring, tests, live structural verification and drift hooks, and hands off to image-provider or video-provider for vendors that also do those.
---

# 3D model providers

**Read `.claude/skills/provider-standards/SKILL.md` first.** It holds the rules
every provider shares: auth and credentials, `api_base`, vendor-doc
citations, pricing, retries, tests and drift hooks. 3D is the newest family
and the strictest one. Every completed generation is a promise that three
separate observers check, every output is re-hosted (unless the request keeps
nothing, when the vendor's own files are handed out), and vendor bytes are
parsed as untrusted input. Read this whole skill before writing code.
`references/vendor-notes.md` holds what's known about each 3D vendor.

## Pick your path

| You're asked to | Path |
|---|---|
| Add a 3D model on an existing 3D adapter (`model3d/{fal,meshy,runway,tokenhub,tripo}.rs`) | [A](#a-model-on-an-existing-3d-adapter) |
| Update a carried 3D model (formats, params, price) | `provider-standards/references/touchpoints.md` section B, plus [Writing the adapter](#writing-the-adapter) if the request shape changes |
| Retire or rename a 3D model | `provider-standards/references/touchpoints.md` section C |
| Add 3D for a vendor litegen already has (hunyuan, replicate…) | [B](#b-3d-for-a-vendor-litegen-already-has) |
| Add a new 3D vendor (rodin, stability…) | [C](#c-a-new-3d-vendor) |
| Fix a 3D adapter | Write the failing test first (wiremock, conformance or the 3D API suite), then fix the adapter, then work through [Done](#done) |

## How 3D generation works here

- **The contract** lives in `litegen-core/src/providers/mod.rs`:
  - `Model3dProvider::generate(model, base, extras, materialized)` submits
    the job and returns a `Model3dGenerationHandle { provider_job_id,
    provider, model, stage_context }`.
  - `poll_status(handle)` returns `Model3dGenerationPollResult { status,
    progress, files, error, metadata, notes }`, built with its `at`, `failed`
    and `standing_aside`. `notes` is what the result lacks though the job is
    worth delivering (a texture that is gone): every mesh delivered lists it
    in its manifest.
  - `files` holds **downloaded bytes**: `Model3dFile { kind:
    Mesh|Texture|Preview, format, content_type, bytes, polycount, width,
    height }`.
- **The mode comes from the refs**, never from a param: no refs means
  text-to-3D, an `init` ref means image-to-3D, and `view-<name>` refs (any
  `ImageView`: front, left, back, right, the diagonals, top, bottom) mean
  multiview. The validator refuses `init` beside views, views without
  `view-front`, and a gap in a row's `ref_inputs.view_order`.
- **`generate()` only submits.** It runs under the router's 120 s attempt
  timeout and up to two retries, and each retry is a new billed vendor job.
- **`stage_context` is what finds the job again.** Put the endpoint, the
  vendor's status and result URLs, and the job's mode there. The handler
  persists it to the row as `metadata.stage_context` at submit, and the
  poller reads it back after a restart. It never changes after that. The row
  is written before the context is, so a poll without one must still find
  the job, by its id and the model (fal's `any_endpoint`).
- **A generation is one billed vendor call.** What a vendor sells as a next
  step on a result (a rig, an animation) is a generation of its own, chained
  by `source_model`. Never start a second billed call from a poll: the
  client's poll and the poller would each start, and each bill, their own.
- **A free vendor check before the billed call** (Tripo's `rig-check`) is
  `Model3dProvider::preflight`. The handler runs it after the caller's
  limits and before the submit; `Preflight::Refuse { code, .. }` answers 422
  (400 for a `param_…` code) and bills nothing, and `Proceed { context }` reaches `generate` as
  `extras.preflight` (an uploaded file's token, say).
- **Two observers.** Client polls (`GET /v1/models3d/{id}`) go through the
  router, reusing the instance that submitted the job, and fall back to the
  row on error. The background poller builds a fresh instance with the org's
  BYO credential, possibly in another process or after a restart. Both can
  see the same job finish, but only one downloads and delivers it: a delivery
  slot and a lease on the row, claimed when your adapter asks the poll's
  `FetchGate` (`delivery_lease::DeliveryGate`), before any download (see
  [Poll](#writing-the-adapter)). The other reports `processing` until the
  holder's terminal write. So `poll_status` may be called again on a job
  that already completed, and must answer the same way.
- **The completion pipeline is core code; don't duplicate it in the adapter.**
  When you return `Completed` with files, core runs three steps:
  1. `model3d_deliver::deliver` reads the vendor's mesh, normalises it
     (orientation, unique names, no required extension), derives every
     promised container and measures each into its `scene` manifest. It
     runs on a blocking thread, and keeps the vendor's files as `original`
     assets whenever it changed anything. WebP and KTX2 (Basis Universal)
     textures become PNG (`normalize::transcode_textures`). With
     `ktx2_textures: keep` (`DeliveryPlan.ktx2_textures`), the glb and gltf
     it derives keep a KTX2 as the vendor made it, which makes
     `KHR_texture_basisu` required there; every other container still gets
     PNG. With `output_packages`
     (`DeliveryPlan.packages`) it also writes each promised container as a
     package and, where that is more than one file, adds its zip
     (`mesh::zip::write_package`) as an asset of kind `package`, after every
     other file, with a manifest measured from the package.
  2. `rehost_model3d_files` uploads every file to the app's BYO bucket or
     the global store, under
     `{prefix}/{generation_id}/{model|texture|preview|original}[_n].{ext}`
     (a package as `package_{format}.zip`), all in the same tick.
  3. A job without a mesh, or without every promised container, has failed.
     `deliver_poll` decides it between the two steps, so nothing is stored
     for a failed job, and one litegen couldn't write itself is named with
     the writer's reason. The row read-back enforces the same.

  A generation that keeps nothing (`keep_outputs: false`,
  `DeliveryPlan.keep_nothing`) skips steps 1 and 2. Its assets are the
  vendor's files, from each `Model3dFile.source_url`, so **set `source_url`
  to the URL every file was downloaded from**. Such a request may promise
  only the formats the vendor makes itself (400 `format_needs_keeping`
  otherwise), and may not ask for packages (400 `option_needs_keeping`).
  Of those, it gets only what its one vendor job returns
  (`ModelSchema::keep_nothing_refusal`): the one container the job is asked
  for, or, on a row with `output_formats.returned_together`, its glb and
  each container of that list the vendor is asked for (an fbx under
  `format_source: glb` is not); asking for more is refused with
  `format_needs_keeping` too. Its files aren't downloaded: the delivery gate
  answers `Fetch::LinksOnly` and the adapter checks each link instead (see
  [Poll](#writing-the-adapter)).
- **Billing** is once per generation, at submit, by the row's price and its
  `variable_pricing` rules.
- **The consumer contract.** aipix, the first 3D consumer, coded against
  wire shapes that are now fixed:
  - media type `model3d` and routes under `/v1/models3d/…`;
  - a completed generation carries one mesh asset per promised container,
    all with absolute URLs. `mesh()` and `result_url` prefer glb when it's
    present, but a request for `[fbx]` alone completes with no glb;
  - `strict: false` drops unsupported params, and fields the request type
    doesn't have, and reports them in `X-Litegen-Dropped-Params`;
  - params are first-class and carry a `label` and `description`.

  Its contract lives in the aipix repo and is summarized in
  `docs/superpowers/specs/2026-08-19-3d-model-generation-design.md` §14.1.
  A provider task doesn't change wire shapes.

## The `output_formats` promise

`output_formats` is unlike every other param. Other params are hints a
vendor may ignore; this one is a **promise**, enforced after the vendor has
been paid.

- **In YAML** it is `kind: string_array`.
  - `enum_values` lists what the **vendor emits natively** for this
    endpoint, verified in its schema. It must include `glb`, which the loader
    enforces, and use the canonical spellings in `Model3dFormat`
    (`types/mod.rs`; on 2026-10-12: glb, gltf, obj, stl, ply, fbx, usdz,
    usda, 3mf, dae).
  - `max_items` is the number of **vendor jobs** one generation can make,
    not how many formats a caller may name. A scalar format field means
    `max_items: 1`.
  - `default` is `[glb]`.
  - `returned_together` lists the containers one vendor job returns
    together, when it returns several: Meshy's rig and animate and fal's
    Meshy rig name a glb and an fbx at once (`[glb, fbx]`). Set it only
    then; left out, a job returns the one container it is asked for. The
    loader checks it sits within `enum_values` and holds `glb`. It decides
    what a generation that keeps nothing can be promised (above).
- **The API advertises** what can be delivered: the native formats, plus
  every container litegen can derive, as long as at least one native format
  is readable. It also exposes `derivable_values`, and serves as `default`
  the list a request that omits `output_formats` resolves to (never empty:
  `[glb]` when the row declares none).
  - The derivable set is `model3d_convert::derivable_formats()`. Since the
    mesh conversion work landed (2026-10-12), it is all ten `Model3dFormat`
    containers. `docs/superpowers/3d-format-conversion.md` describes what
    each conversion preserves. Read the function rather than assuming the
    set.
  - So a promised container now goes missing only when the vendor's own file
    can't be read: a GLB that requires an extension the reader doesn't
    implement, or a corrupt one, for example (see below; Draco and meshopt
    are read). `mock/partial-3d` models exactly that case, with
    `EXT_litegen_mock_undecodable`.

  Beside `params`, `GET /v1/models/{id}` serves `litegen_params`: the
  placement fields litegen applies to every mesh (`ground`, `center`,
  `height_m`). A row never sets it, and the loader refuses one that does.
  A row that declares its own `height_m` (today the rigs) keeps it in
  `params` instead, and one without a `max` is served with litegen's
  10,000 m ceiling, which the validator holds it to.
- **Validation** checks that every requested format is deliverable, and that
  `vendor_jobs_needed(requested) ≤ max_items`. A non-derivable format costs
  one job, and all the derivable ones together share a single source job.
  A format `prefers_vendor_native` marks but that is also derivable still
  counts as derivable for this budget. So Rodin, with `max_items: 1`, serves
  `[glb, fbx]` from ONE vendor job: its own fbx, chosen through
  `prefers_vendor_native`, with the glb derived from that fbx.
- **The adapter asks the vendor for exactly one container.** Choose it with
  `model3d_convert::asks_vendor_for(format, extras.format_source)`, never by
  testing derivability yourself. By default (`format_source` unset or
  `native`) that is `prefers_vendor_native(format)`: true for anything
  litegen can't derive, and *always* for fbx and usdz, because a vendor's own
  export may carry rigs and materials that a conversion from glb doesn't. A
  client that sends `format_source: "glb"` gets the vendor's GLB and litegen
  makes fbx and usdz from it: only an underivable format is then asked for.
  - First choice: a requested format it returns true for, when the endpoint
    offers it.
  - Otherwise `glb`, when offered: it's the default conversion source.
  - Otherwise the first requested format the endpoint offers, then the
    endpoint's default.

  An endpoint with no format field gets no field at all; an undefined field
  is a 422, not a no-op. `vendor_format` in `model3d/fal.rs` implements
  exactly this. Its tests exist because the first version got it wrong and
  was billed for it. On 2026-10-12 they were
  `the_vendor_is_asked_for_glb_unless_a_format_only_it_can_make_was_promised`
  and `rodin_is_asked_for_its_own_fbx_rather_than_a_conversion`.
- **Return what came back**, tagged with its real format. Never convert,
  rename or fabricate a container. Conversion is core's job, and a
  plausible-but-broken file surfaces at the customer instead of at us.
- **Delivery needs a vendor file that litegen can read.** Every finished
  job goes through one delivery step (`proxy/model3d_deliver.rs`) that reads
  the vendor's mesh, normalises it (orientation, unique node names, WebP
  textures to PNG, no required glTF extension), derives the promised
  containers and measures each into the asset's `scene` manifest. The glb
  reader refuses any `extensionsRequired` entry outside its allowlist.
  `KHR_mesh_quantization` has been read since 2026-10-12, and Draco
  (`KHR_draco_mesh_compression`) and meshopt (`EXT_meshopt_compression`,
  `KHR_meshopt_compression`) since mesh-gaps item 2 (2026-11-06), so a
  compressed vendor file converts like a plain one, under the reader's
  limits (`mesh/draco.rs`: a Draco primitive past 24 MB of decoded
  attributes, the ceiling set to bound the decoder's memory on the shapes
  measured, strips and grids, or past its header's faces-per-point
  pre-check, 5 by default, each limit configurable in `mesh.draco`; a
  primitive in any mode but TRIANGLES or TRIANGLE_STRIP, a point cloud or a
  pre-2.2 bitstream is refused by name). What litegen delivers is never
  compressed; the vendor's compressed file is kept as `original`. A
  keep-nothing request hands out the vendor's file as it came, compressed or
  not. A vendor file litegen can't read
  fails the WHOLE generation *after* the vendor has billed, even when that
  container alone was asked for. Prove in the live run that the real vendor
  file parses and converts. If it doesn't, stop and raise it.

## A. Model on an existing 3D adapter

1. Read the endpoint's own schema (for fal:
   `https://fal.ai/api/openapi/queue/openapi.json?endpoint_id={slug}`), its
   API page and its pricing (fal: `https://fal.ai/models/{slug}/llms.txt`),
   and note the dates. Fields differ sharply between endpoints. The format
   param alone is spelled four ways on fal, and most endpoints have none.
2. Write the conformance facts first, in
   `litegen-core/tests/model3d_conformance.rs` (or `catalog_conformance.rs` if
   that file is where 3D facts live in your checkout). That file already
   requires `docs_url` on every non-mock 3D row. Watch the new facts fail.
3. Add the row (template in `references/adapter-template.md`): `docs_url`,
   the `@see` schema and pricing lines with the quoted price, native-only
   `output_formats`, `capabilities` that match the roles, the seed range
   from the schema, and vendor knobs in `extra_allowlist`.
4. Add an endpoint-spec arm with an `@see` triplet (API page, schema,
   pricing), listing:
   - the text and image endpoints, empty where a mode doesn't exist;
   - the image field name and whether it's an array;
   - the format field and its values;
   - the seed ceiling;
   - the texture and material fields.

   For a fal slug, also add the id to `fal::MODELS`. Two tests tie it to
   the catalog in both directions:
   - `every_fal_3d_row_is_served_here_and_every_arm_is_in_the_catalog`;
   - `each_catalog_row_declares_exactly_what_its_endpoint_takes`. It checks
     that `output_formats` matches the endpoint (or is `[glb]`), the seed
     range, `texture`/`pbr` exactly when the endpoint has those fields, an
     `extra_allowlist` that excludes mapped fields, the `url` form, `init`
     required exactly when there is no text arm, a `docs_url` containing the
     endpoint, and `prompt.max_length: 0` exactly when there is no prompt
     field.
5. Map the id to every endpoint it uses in the drift definition, and make
   sure a typings source covers each one.
6. Run the checks in [Done](#done), and prove the row live before you claim
   any format beyond glb.

## B. 3D for a vendor litegen already has

Here the vendor is already integrated for images or video (Runway's meshes
use the `runway` key, for example), and you're adding 3D.

1. Reuse the vendor's provider name, `AuthSpec`, credential handling,
   `api_base` default and env vars. Runway 3D is `runway`, not a new name.
   The customer's existing key must just work.
2. Create `providers/model3d/<p>.rs` and add `pub mod <p>;` to
   `providers/model3d/mod.rs`. Import the vendor's shared `pub(crate)`
   helpers, or move shared logic into them. Signing helpers (TC3 for
   Hunyuan3D) already live in `providers/auth/`.
3. In `proxy/registry.rs`, add the import, an arm in
   `build_model3d_provider`, and the name in `MODEL3D_PROVIDERS`.
   `provider_catalog()` then reports the `model3d` modality, and the
   dashboard form and `/health` both update by themselves.
4. Add the rows to the vendor's YAML file in a 3D section.
5. Test that the stored dashboard credential configures the new 3D adapter
   (`registry.model3d_provider_for_request("<p>", Some(…)).await`).
6. Do everything in path A for each model, then wire the rest from
   `provider-standards/references/touchpoints.md` section D: the drift
   sources, the landing (its 3D tags follow the catalog once you run the
   sync scripts), the README and a live run.

## C. A new 3D vendor

1. Check `references/vendor-notes.md` and confirm against the vendor's live
   docs. Settle these questions before writing code:
   - Is access self-serve? (Rodin direct is a Business-tier purchase.)
   - Is generation sync or async?
   - Is a finished mesh one billed call, or several?
   - Which formats come out natively?
   - Are textures inside the mesh or separate?
   - When do download URLs expire?
2. If the vendor answers with the mesh itself, read
   [Synchronous vendors](#synchronous-vendors) first. If one mesh takes
   several billed calls, stop: litegen makes one per generation. Either may
   need a core change, and that is the user's call.
3. Build the adapter from `references/adapter-template.md`, tests first.
4. Wire everything in `provider-standards/references/touchpoints.md`
   sections D and E.

## Writing the adapter

**Submit**

- **Use one endpoint-spec table per model** (the fal pattern) whenever
  endpoints differ in field names, arity or ranges. Read each spec from that
  endpoint's own schema; don't share a vocabulary across endpoints.
- **Choose the endpoint from the refs.** A missing mode is an empty arm, and
  the adapter answers it with `InvalidRequest` before any vendor call.
  TRELLIS and Hunyuan3D require an image, so a text-only request is refused,
  and the YAML marks `init` as `required`.
- **Place each view where the endpoint takes it** (fal: `Views` in the
  endpoint spec). A field per view (Hunyuan 3.1's `left_image_url`, …) is
  `Views::Named`. One list read by position (Tripo's `image_urls`, `[front,
  left, back, right]`) is `Views::Ordered`, and the row declares the same
  order as `ref_inputs.view_order` so the validator refuses a gap before
  billing. Whose "left" a vendor means is rarely documented: prove it with
  an asymmetric fixture, or mark the mapping unverified.
- **Image refs** go in the vendor's form: a URL, a base64 data URI (Meshy
  accepts one), a vendor file token after an upload (Tripo), or multipart
  (Stability, Rodin direct). If a ref can't be sent, refuse the request
  rather than submitting without it, because the caller paid to upload it.
  On a `url`-form row, base64 and blob refs arrive as an inline `data:` URI,
  so check whether the vendor accepts those; where it doesn't, the row says
  `data_uri: false` and litegen publishes the image at its own address.
- **Canonical params map to vendor fields:**

  | litegen param | Vendor field |
  |---|---|
  | `texture` | the vendor's texture toggle (Hunyuan3D `textured_mesh`) |
  | `pbr` | the vendor's material field (Rodin `material: PBR\|Shaded`: off means flat shading, not "no material") |
  | `target_polycount` | Meshy `target_polycount`, Tripo `face_limit`, Stability `vertex_count` |
  | `topology` | Meshy `topology`. Tripo's `quad` *forces FBX output*, so map it only together with that format side effect. |
  | `symmetry` | Meshy only, and Meshy deprecated it. Don't add it to new rows. |

- **Refuse an out-of-range seed; don't clamp it.** Rodin's seed is a u16, so
  a larger value is a 422 at the vendor, and clamping would stop `seed`
  meaning "reproducible".
- **Merge `extra` through `providers::extra_fields`, before the fields you
  own** (rule 11). Vendor-specific knobs (Rodin `tier`, TRELLIS
  `mesh_simplify`, Hunyuan `octree_resolution`) are `extra_allowlist`
  passthroughs, each typed in `extra_params` (catalog-yaml.md).
- **Return the handle** with `stage_context` set to `{endpoint,
  status_url, response_url, …}`.

**Poll**

- **Map statuses, including the vendor's quirks.** fal reports a failure as
  `COMPLETED` plus `error` (with `error_type`). Rodin's state is `Done`.
  Tripo has its own vocabulary, including an `unknown` it asks to be polled
  again. Read the docs for each vendor, list its in-progress states, and
  fail any other state at once, naming it
  (`providers::video::unknown_state_message`), as the video adapters do.
- **On terminal success, name the files and hand them on.** Write a
  `files_of(&task) -> Result<Vec<ResultFile>, String>`: every file the job
  wants, or why it has failed (`Err`: "finished without a glb"). Then
  `ResultFiles::deliver(gate, named, again, meta)`
  (`providers/model3d/download.rs`) does the rest, the same for every
  vendor. Never download, or ask the gate, yourself.
  - Put the poll's body in `poll_status_gated(handle, gate: &dyn FetchGate)`,
    and have `poll_status` call it with `&crate::providers::AlwaysFetch`.
  - `deliver` asks the gate once, before any download. When another observer
    delivers the job, it reports the job still `processing`. When the turn
    was long in coming (`REFRESH_LINKS_AFTER`, 10 s), it awaits `again`, a
    future that reads the task once more and names its fresh links, since a
    signed URL can expire while the poller waits for a delivery slot.
  - fal reads its result only after the gate, so it asks `download::turn`
    first and then calls `ResultFiles::finish`.
  - A job that keeps nothing (`keep_outputs: false`) has its links handed
    out, so each is only checked: one ranged GET per file
    (`Range: bytes=0-0`, never HEAD, since a presigned link's signature
    covers the method; the body is never read), with the size from
    `Content-Range` in `Model3dFile.size_bytes` and `bytes` left empty.
  - Downloads carry no key, follow no redirect, reach public addresses only
    and stop at 128 MiB. Error messages never hold the link: it is signed.
  - An adapter that downloads nothing in its poll (a synchronous vendor's
    stashed bytes) keeps the trait's default, which never asks: the caller
    then claims after the poll.
- **Say what each file is to the job (`Part`).** That decides what one that
  is gone (404, expired, refused, too large) costs:

  | `Part` | Gone | The job keeps nothing |
  |---|---|---|
  | `Mesh` (the glb, or the one container asked for) | the job fails | fails |
  | `Container` (the vendor's own fbx beside its glb) | litegen makes it from the mesh | fails: nothing converts it |
  | `Texture` (Rodin's `textures`) | delivered without it, with a note on the mesh | delivered without it |
  | `Preview` | skipped | skipped |

  A failure that may pass (5xx, 408, 429, a dropped connection) is a
  retryable `Err` for every part but a preview: the caller pays for them
  all, so the next tick asks again.
- **Give the format the vendor names.** Without one (`None`), it is the
  link's extension (object stores label everything
  `application/octet-stream`), then the content type, then `glb`. Set
  `name`, `content_type`, `width` and `height` where the vendor gives them.
- **Completed without a mesh, or with an error, is `Failed`** with the
  vendor's own message. The guard would fail it anyway, but this way the
  vendor's reason reaches the caller.
- **Verdicts are `Ok(Failed)`; `Err` means "we don't know yet"** (from the
  trait docs on `Model3dGenerationPollResult`).
  - A vendor failure, or a job that finished but whose result can no longer
    be fetched (an expired or gone asset URL), is
    `Ok(Model3dGenerationPollResult::failed(why, metadata))`. That takes the
    terminal path and fires the webhook. `why` is a `Failure`
    (`providers/failure.rs`): `Failure::by_vendor(words)` when the vendor says
    that it made nothing, or its pages that it doesn't bill it, and
    `"words".into()` for everything it may bill all the same (a success that
    names no file, a result that is lost or withheld).
  - A transient poll or download error (5xx, 408, 429, timeout) is a
    retryable `Err`, and the poller retries the whole poll next tick.
  - A non-retryable `Err` is only for a state you can never learn, such as
    a 404 on the status call. The poller reaps those rows: failed, refunded
    and webhooked, with the poll error as their only reason. (After a 401 it
    waits: it sees that the key is the trouble.)

- **Progress** is the vendor's percentage when given. fal reports only queue
  position, so it uses a fixed 50 rather than inventing a curve.

**Cancel**

- `Model3dProvider::cancel(handle)` is a best-effort hook. When a caller
  cancels, the row is already `cancelled`, and this call only decides
  whether the *vendor* keeps working and billing. If the vendor has a cancel
  endpoint (fal does), implement it, and return `NeverRan` when its answer
  (or its documents) says that the job never ran, else `Requested`; or
  `AlreadyFinished` or `NotFound` (`CancelOutcome` in `providers/mod.rs`).
  litegen's row being `pending` says nothing of what the vendor had begun.
  Otherwise keep the default `Unsupported`. A synchronous vendor's adapter
  can drop the stashed bytes and answer `AlreadyFinished`. After either of
  these litegen polls once, with a gate that stands aside, to hear whether the
  job had failed and what the vendor bills of it: `poll_status_gated` downloads
  nothing then.

## Synchronous vendors

- Some vendors (Stability SF3D and SPAR3D) return the GLB in the response
  body. The trait is submit-and-poll, so the adapter calls the vendor inside
  `generate()`, keeps the bytes, and returns a handle whose poll returns
  `Completed` with those bytes. Getting this right:
  - **Use a process-wide store.** Make it a `static` (`OnceLock<RwLock<HashMap<…>>>`,
    like `jobs()` in `model3d/mock.rs`), never a field on the adapter. The
    submit, the client polls and the poller can each run on a different
    instance, and the poller builds a fresh one every tick.
  - **Keep each entry until a sweep removes it,** because both observers may
    ask. Bound the store with a TTL and a total byte cap.
  - **Set the client timeout under the router's 120 s attempt,** and make
    every failure after the request is sent non-retryable. The vendor may
    already have billed, and a router retry is a second billed call.
  - **On a miss** (a restart, or another replica holding the bytes, since each
    process runs its own poller), return a *retryable* error for a short
    grace window after submit. Put `submitted_at` in `stage_context` so you
    can tell. After the window, return `Failed` with an explicit message
    ("result lost before storage; the vendor billed it; resubmit"). Never
    leave it `Pending` forever.

  A restart in that window loses a billed result. Raise this with the user
  before you build. The durable alternative is a core change: re-hosting at
  submit time.

## The catalog row

A full annotated template is in `references/adapter-template.md`. The parts
specific to 3D:

- **`capabilities`** are some of `text_to_3d`, `image_to_3d` and
  `multiview_to_3d`. Each needs its roles: `image_to_3d` needs an `init` role,
  and multiview needs at least two `view-*` roles
  (`every_3d_model_advertising_image_modes_declares_the_matching_ref_roles`).
  A 3D row may not declare `size`, `duration_seconds` or `aspect_ratio`,
  and declares `fps` only beside `animations` (clips have a frame rate).
- **Prompt.** Use `prompt.required: false` when the image modes need no
  prompt, and take `max_length` from the schema. An endpoint with no prompt
  field at all (TRELLIS) declares `max_length: 0`: strict callers then get
  `param_unsupported` and lax callers have the prompt dropped, so a prompt
  never reaches a schema that lacks the field.
- **`docs_url`** is required, along with the `@see` schema and pricing
  lines.
- **Price** is the vendor's price for the default request. Give what the
  vendor charges more for (textures, an add-on, more faces) its own
  `variable_pricing` rule, as provider-standards' `references/catalog-yaml.md`
  describes: litegen charges by them.
- **`display_name`** names an aggregator host: "TRELLIS (Fal)".
- **`native_orientation`** (`{up, front, evidence}`) only once a live run has
  shown the axes the vendor builds along: open a real result and see which
  way the subject faces. litegen then turns that vendor's meshes to +Y up,
  +Z front and keeps the vendor's file as an `original` asset. Without it
  the mesh is never turned and its manifest says `front: "unverified"` —
  the honest answer, never a guess.

## Tests

Write these in the adapter's `#[cfg(test)] mod tests`, using the idioms in
`provider-standards/references/testing.md`:

- [ ] **Resolution ↔ catalog, both ways**: every `media_type: model3d` row
      for the provider resolves to an endpoint, and every arm in the
      adapter has a catalog row. Iterate the catalog; don't copy the list.
      fal's `every_fal_3d_row_is_served_here_and_every_arm_is_in_the_catalog`
      together with its `pub const MODELS` is the pattern.
- [ ] **Vendor format choice**:
  - a format `prefers_vendor_native` selects (fbx, usdz, or anything
    litegen can't derive) is asked of the vendor;
  - with `format_source: glb`, a promised fbx or usdz asks for the glb
    (`asks_vendor_for`; `an_fbx_made_from_the_glb_asks_tripo_for_its_glb`
    in `tripo.rs` is the test);
  - derivable requests ask for glb when it's offered;
  - an endpoint without a format field gets no field.
- [ ] **Submit**:
  - each endpoint's path and auth (one test uses a pooled key);
  - the image field's spelling and arity per endpoint;
  - texture and material mapping;
  - the seed ceiling, refused when out of range;
  - a text-only request to an image-only row refused with no HTTP call;
  - the `stage_context` contents.
- [ ] **Poll**:
  - success downloads the mesh (wiremock serves a small GLB) and tags
    `kind`, `format` and `content_type`;
  - a gate that says `StandAside` downloads nothing and answers
    `processing`; after a long wait for the gate, the job's links are read
    again;
  - a gate that says `LinksOnly` downloads nothing: each file comes back
    with its link, its `size_bytes` and no bytes, and a dead mesh link
    fails the job;
  - success with an error → `Failed` carrying the vendor message;
  - success with no mesh → `Failed`;
  - a texture that fails to download is skipped, not fatal;
  - an oversized asset is refused;
  - a handle rebuilt from the row (`provider_job_id` + `stage_context`)
    polls correctly.
- [ ] **Format detection**: the URL extension wins over the content type, a
      query string isn't mistaken for an extension, and the fallback is
      `glb`.
- [ ] **Error envelopes**: every shape the vendor documents gives a usable
      message (fal has three).
- [ ] **Conformance facts**: `output_formats` native values and `max_items`,
      the seed range, required roles, mode capabilities and `docs_url`.
- [ ] **Core suites still pass**: `cargo test --test api model3d_api::` and
      `cargo test --test model3d_validation`, and `--lib proxy::poller` if you
      touched anything near them.

## Live verification (the bar for 3D)

The 3D bar is higher, because a wrong claim costs a billed generation that
then fails. The 2026-09-12 fal runs set the standard:

- Put live tests in `litegen-core/tests/live_model3d.rs`. Each one there
  submits, polls, and has litegen's delivery step make the other containers
  from the downloaded GLB (`delivers_four_containers_from_one_glb`): call it
  for your model. They're `#[ignore]`d and billed; run them with
  `cargo test --manifest-path litegen-core/Cargo.toml --test live_model3d -- --ignored --nocapture`.
- Run one real generation per endpoint and mode you added. Ask for every
  format you advertise, including any fbx or usdz.
- **Download every asset and check its structure**, not just that it's
  non-empty:
  - glb: `glTF` magic, version 2, declared length equal to actual length;
  - obj: no `mtllib`/`usemtl`;
  - stl: `84 + 50n` bytes, with a header that doesn't start with `solid`;
  - ply: `binary_little_endian`, with header counts that match;
  - fbx: the `Kaydara FBX Binary` header.

  Triangle and vertex counts must agree across derived formats.
- **Render-verify the vendor's real files.** Save what the vendor returned
  to a directory, then run
  `cargo run --example mesh_matrix -- /tmp/m --fixtures none --import <dir>`
  from `litegen-core`. Next, run `node verify.mjs /tmp/m /tmp/report` in
  `scripts/mesh-verify` (after `npm ci`). That renders the vendor's original
  with its own loader, compares it with litegen's reading, and checks every
  derived container with independent readers. `scripts/mesh-verify/README.md`
  explains the report.
- Let one job finish through the **background poller**, with no client
  polling.
- Fire each new validation rejection and confirm it costs $0 (no vendor
  call).
- Give the date, cost, what was proven and what wasn't in the report. If you
  couldn't run it, write "not verified live" there, plainly.

## Vendors that do more than 3D

- **The vendor already has images or video in litegen.** Follow path B. Do
  any image or video work with the `image-provider` or `video-provider`
  skill.
- **Some 3D vendors also do images** (Stability, Tencent), and aggregators do
  everything (fal, Replicate). Keep one provider name, one `AuthSpec`, one
  credential and env var, and one drift definition per vendor.
- **If the sibling adapter is legacy** (it hand-writes auth or hard-codes
  hosts outside `api_base()`), match the standard, not the sibling, and
  report the mismatch.

## Done

- [ ] Everything under "Before you report" in
      `provider-standards/references/testing.md`, including
      `model3d_conformance`.
- [ ] The touch points for your path, checked against
      `provider-standards/references/touchpoints.md` (whichever of sections
      A–E applies).
- [ ] Your model's column added to the canonical-vocabulary table in the
      module docs of `litegen-core/src/providers/model3d/mod.rs`. Fill a cell
      only where the vendor's schema has the field and a test asserts the
      outbound name.
- [ ] A report in the shape given under Finish in provider-standards. Say
      exactly which formats were proven live and which only exist in the
      schema.
