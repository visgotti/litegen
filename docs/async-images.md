# Late and async images

Most image vendors answer in one call. Some run a job instead and are polled
until it finishes: BFL, Replicate, Kling, Leonardo, Luma, Runway, Vidu
and Tripo (its multiview images), and
TokenHub for its Kling and Vidu models (`tokenhub/kling-image-*` and
`tokenhub/vidu-image-q2`), Alibaba for its Wan and Vidu ones
(`alibaba/wan2.7-image*` and `alibaba/vidu-image`) and Ideogram for its 4.5, 4.6 and vector models and
Replace Background. So does fal for FLUX 3 and 3.1 Image and for the image
models it resells from other vendors (`fal/nano-banana-3`, `fal/gpt-image-2`,
`fal/seedream-5.5` and the rest), but not for its other FLUX models, SDXL,
Recraft, Bria, background removal and SAM. For the ones that run as jobs,
litegen never loses an image to its own deadline, and a caller can choose not
to wait at all.

## A job that outlasts the vendor timeout

litegen waits for an image call as long as the vendor timeout
(`vendor_timeout_seconds`, [gateway-settings.md](gateway-settings.md)). A
job still running then isn't lost: the vendor keeps it, and litegen delivers
it when it finishes.

- The call answers `504 vendor_timeout`, as it always did, so a client that
  treats a 504 as a failure behaves as before. The error now also carries
  `generation_id` and `status: "processing"`:

  ```json
  {"error": {"code": "vendor_timeout", "retryable": false,
             "vendor_job_id": "…", "generation_id": "litegen-img-…",
             "status": "processing"}}
  ```

  Don't send the request again: the vendor is still running, and billing,
  the first one.
- The background poller asks the vendor about the job. When it finishes,
  litegen keeps the image where any image of the app is kept (the app's own
  bucket, or litegen's store), the generation becomes `completed`, and the
  key's webhook fires. `GET /v1/images/{id}` then answers as the call would
  have (below), its links handed out in the app's access mode
  ([storage-access.md](storage-access.md)).
- The vendor asked is the one that took the job. On a model route that is the
  deployment's vendor, which need not be the model's own: the generation's
  `provider` names it. The poller asks with the key the job ran on: the org's
  own key for that vendor, or the gateway's. Of a pool of keys, it is the one
  that took the job ([provider-config.md](provider-config.md#api_key-api_keys)).
- On a model route, the deployment's `timeout_seconds` is the time limit, and
  the job is delivered later only when that deployment's vendor runs jobs.
- A job the vendor fails ends `failed` with the vendor's reason, refunded,
  with its webhook.

## Asking not to wait

`Prefer` (RFC 7240) on `POST /v1/images/generations`:

| Header | litegen answers |
|---|---|
| `Prefer: respond-async` | `202 Accepted` as soon as the vendor has the job. |
| `Prefer: wait=10` | the image, if the job finishes within 10 s; otherwise `202`. |
| `Prefer: respond-async, wait=10` | the same as `wait=10`. |

The `202` answer is the generation to come:

```json
{"id": "litegen-img-…", "object": "image.generation", "status": "processing",
 "model": "bfl/flux-pro-1.1", "created": 1793712202}
```

with `Location: ../generations/{id}` (relative to the URL you sent the request
to, so it holds under any prefix the API is served at) and `Preference-Applied`
naming what was honoured. Ask for it by its id, or wait for the key's webhook.

## Reading an image by its id

`GET /v1/images/{id}` answers what the call answers, with how far it has come:

```json
{"id": "litegen-img-…", "status": "completed", "progress": 100,
 "model": "bfl/flux-pro-1.1", "provider": "bfl",
 "data": [{"url": "https://…/image_0.png", "content_type": "image/png",
           "width": 1024, "height": 1024, "index": 0}],
 "usage": {"cost_usd": 0.04, "tokens": 40, "cost_source": "estimated"},
 "created": 1793712202}
```

- `status` is `pending` or `processing` until it is `completed`, `failed` or
  `cancelled`. `data` is empty until then, and `error` says why one failed.
- An image is there by its URL, never inline, whatever `response_format` the
  request asked for. `GET /v1/generations/{id}/assets/{index}` hands out the file
  to a litegen key.
- `files_kept_until` says how long litegen keeps the image. Absent, it stays
  until somebody deletes it ([how long files stay](storage-access.md#retention-and-deleting)).
- One that kept nothing (`keep_outputs: false`), or whose files were deleted
  since (`files_deleted_at` says when), has an empty `data`.
- A poll every two seconds is plenty: litegen itself asks the vendor every five.
- It takes the `generate` scope, as `GET /v1/videos/{id}` and
  `GET /v1/models3d/{id}` do. `GET /v1/generations/{id}` has the whole record,
  with what was asked for, and takes `read` too.

## When litegen waits all the same

litegen honours the preference only when the image can be delivered later:

- the model's vendor runs jobs (those above). On a model route, every
  deployment's vendor must, since which one takes the job isn't known until
  it runs;
- the request keeps its output (a request that keeps nothing has nowhere to
  deliver it from);
- the request isn't an edit that litegen finishes itself (`preserve_unmasked`, which
  pastes the original back outside the edit area).

Otherwise the call is synchronous, as without the header, and
`Preference-Applied` is absent. The RFC lets a server ignore a preference.

On a model route the wait holds at the deployment that takes the job, and
never runs past that deployment's `timeout_seconds`. When its vendor says in the
meantime that the job came to nothing, the next deployment has what is left of
the wait. When the wait runs out first, the job runs on at that deployment: it
isn't sent to the next one, and it doesn't count against the deployment's
circuit breaker. The deployment's own `timeout_seconds` running out still
counts, as without the header.

## Through MCP

The MCP tool `generate_image` asks with `wait=45`, or with the seconds its
`timeout_seconds` says, because many MCP clients give a call up after 60 seconds
([docs/mcp](mcp/README.md)). A `202` reaches the agent as the job with a note to
call `wait_for_generation`, which answers with the image. So does the same call
again under its `idempotency_key`, once the image is there.

## Billing

A job litegen will deliver later is charged when the vendor accepts it, as a
video is at submit. A job that then fails is refunded. A finished one is
billed once.

## In the SDKs

```ts
import { isAccepted } from "@litegen/sdk";

const r = await client.images.submit({ model: "bfl/flux-pro-1.1", prompt: "a lighthouse" }, { waitSeconds: 5 });
const image = isAccepted(r) ? await client.images.waitForCompletion(r.id) : r;
console.log(image.data[0]?.url);
```

```python
r = client.images.submit(model="bfl/flux-pro-1.1", prompt="a lighthouse", wait_seconds=5)
image = r if "data" in r else client.images.wait_for_completion(r["id"])
print(image["data"][0].get("url"))
```

`images.generate` is unchanged: it never asks for a `202`.
