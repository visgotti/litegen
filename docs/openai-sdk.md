# Using OpenAI's SDK

A program that makes or edits pictures with OpenAI's own SDK works with litegen once it has another address and another key. Every vendor's
image models are behind the same calls.

```python
from openai import OpenAI

client = OpenAI(base_url="https://litegen.example.com/v1", api_key="sk_live_…")

made = client.images.generate(model="openai/gpt-image-2.6-flare", prompt="a lighthouse at dusk")
edited = client.images.edit(model="bfl/flux-2-pro", image=open("street.png", "rb"), prompt="make it night")
```

```ts
import OpenAI from 'openai';
import { createReadStream } from 'node:fs';

const client = new OpenAI({ baseURL: 'https://litegen.example.com/v1', apiKey: 'sk_live_…' });

const made = await client.images.generate({ model: 'openai/gpt-image-2.6-flare', prompt: 'a lighthouse at dusk' });
const edited = await client.images.edit({ model: 'bfl/flux-2-pro', image: createReadStream('street.png'), prompt: 'make it night' });
```

`base_url` ends in `/v1`. The key is a litegen key, or the master key.

| Call | Route | |
|---|---|---|
| `images.generate` | `POST /v1/images/generations` | |
| `images.edit` | `POST /v1/images/edits` | Pictures as files, or by URL (`images=[{"image_url": "…"}]`). |
| `models.list` | `GET /v1/models` | With litegen's fields beside OpenAI's. |

OpenAI shut its video API down on 24 September 2026. Clips and 3D models have routes of litegen's own, which its
[SDKs](../sdks/README.md) call.

## What is different

- **A model's id names its provider:** `openai/gpt-image-2.6-flare`, `fal/flux-2-pro`. An id without one is refused with the ids it may mean.
- **`n` is 1.** litegen makes one picture a request. Send several requests for several.
- **`"auto"`** is taken for a size, a background or a quality on every model. One that has no such value is asked for its default, as if the field were
  left out, and that is what the quote is for.
- **What a model doesn't take is refused** (400 `param_unsupported`), not ignored. Send `strict: false` in `extra_body` to have it dropped; the header
  `X-Litegen-Dropped-Params` then says what was.
- **A picture comes by URL** unless `response_format="b64_json"` asks for its bytes. Without object storage the answer has both.
- **There is no streaming.** `stream=True` is refused.
- **A picture isn't paid for twice.** OpenAI's SDKs send a request again by themselves after an error that may pass. Every error of litegen's says
  whether to (`x-should-retry`): not where a vendor may be making the picture already. Against a connection that breaks, send an `Idempotency-Key` in
  `extra_headers`: the same request with the same key gets the first one's answer.

litegen's own fields go in `extra_body`, and its headers in `extra_headers`:

```python
client.images.generate(
    model="fal/flux-2-pro",
    prompt="a lighthouse at dusk",
    extra_body={"seed": 7, "metadata": {"project": "castle"}},
    extra_headers={"X-Litegen-End-User": "customer-42"},
)
```

`user` goes on to OpenAI's own models, as their field for telling a customer's requests apart. For litegen's budgets and blocks of your customers,
name the customer in `X-Litegen-End-User` ([management-api.md](management-api.md)).

## Edits

`image` is the picture to edit. Of several, the first is edited, and the model looks at the others, as far as it takes more than one (its
`ref_inputs` in `GET /v1/models/{id}`).

**A mask is transparent where the picture is to change,** as OpenAI has it, and of the first picture's size. litegen turns it into whatever the model's
vendor takes. The same edit on litegen's own route, `POST /v1/images/generations`, has a mask that is white there and black elsewhere. Each route refuses
the other's masks (`mask_ambiguous`), so that none is read the wrong way round.

`GET /v1/models?supports=image_to_image` lists the models that edit, and `?supports=inpainting` those that take a mask.

An edit is billed, kept, logged and limited as any other picture, and hooks see it as one.
