# Late and async images

Most image vendors answer in one call. Some run a job instead and are polled
until it finishes: BFL, Replicate, Kling, Leonardo, Luma, Runway and Vidu, and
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
  key's webhook fires. `GET /v1/generations/{id}` then serves it, its links
  handed out in the app's access mode ([storage-access.md](storage-access.md)).
- The vendor asked is the one that took the job. On a model route that is the
  deployment's vendor, which need not be the model's own: the generation's
  `provider` names it. The poller asks with the key the job ran on, which
  `metadata.vendor_account` records: `org:{org_id}` for the org's own key for
  that vendor, `platform` for the gateway's.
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

with `Location: /v1/generations/{id}` and `Preference-Applied` naming what
was honoured. Poll `GET /v1/generations/{id}`, or wait for the key's webhook.

litegen honours the preference only when the image can be delivered later:

- the model's vendor runs jobs (those above). On a model route, every
  deployment's vendor must, since which one takes the job isn't known until
  it runs;
- the request keeps its output (a request that keeps nothing has nowhere to
  deliver it from);
- the request isn't an edit that litegen finishes itself (`preserve`, which
  pastes the original back outside the edit area).

Otherwise the call is synchronous, as without the header, and
`Preference-Applied` is absent. The RFC lets a server ignore a preference.

On a model route the wait holds at the deployment that takes the job, and
never runs past that deployment's `timeout_seconds`. When the wait runs out
first, the job runs on at that deployment: it isn't sent to the next one, and
it doesn't count against the deployment's circuit breaker. The deployment's
own `timeout_seconds` running out still counts, as without the header.

## Billing

A job litegen will deliver later is charged when the vendor accepts it, as a
video is at submit. A job that then fails is refunded. A finished one is
billed once.

## In the SDKs

```ts
import { isAccepted } from "@litegen/sdk";

const r = await client.images.submit({ model: "bfl/flux-pro-1.1", prompt: "a lighthouse" }, { waitSeconds: 5 });
const image = isAccepted(r) ? await client.generations.waitForCompletion(r.id) : r;
```

```python
from litegen import is_accepted

r = client.images.submit(model="bfl/flux-pro-1.1", prompt="a lighthouse", wait_seconds=5)
image = client.generations.wait_for_completion(r["id"]) if is_accepted(r) else r
```

`images.generate` is unchanged: it never asks for a `202`.
