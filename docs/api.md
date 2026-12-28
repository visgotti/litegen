# The API: pictures, video, prices and logs

One address, one key, and the same request for every vendor. This page has the
calls most programs need. 3D models have [a page of their own](3d.md), and so do
[managing keys, budgets and organizations](management-api.md) and
[the error codes](errors.md).

Every route and every field is in the OpenAPI document that your server hands out
at `/openapi.json` (no key needed). The [SDKs](../sdks/README.md) for TypeScript and
Python are made from it, and so is what an agent sees over [MCP](mcp/README.md).

## Before the first call

The examples call a server on your own machine. Put your key in a variable, and
send it with each of them: an API key, made under **API keys** on the dashboard, or
the master key.

```bash
export LITEGEN_API_KEY=sk_live_...
curl http://localhost:4000/v1/models -H "Authorization: Bearer $LITEGEN_API_KEY"
```

To make a key by API, with the master key:

```bash
curl -X POST http://localhost:4000/v1/keys -H "Authorization: Bearer $LITEGEN__MASTER_KEY" \
  -H "Content-Type: application/json" -d '{"name": "my-app"}'
```

The answer's `key` is the secret, shown this once. It may generate and read
([scopes, budgets and limits](management-api.md#key-scopes)). `GET /v1/auth/key` says
which key you hold: its name, what it may do, and where.

**OpenAI's own SDK works for pictures.** Give it LiteGen's address with `/v1`, and a
LiteGen key:

```python
from openai import OpenAI

client = OpenAI(base_url="http://localhost:4000/v1", api_key="sk_live_...")
image = client.images.generate(model="openai/gpt-image-2.6-flare", prompt="a red fox in the snow")
```

Its `images.edit` works too, masks included, on every model that edits.
[What is the same, and what isn't](openai-sdk.md).

## Make a picture

```bash
curl -X POST http://localhost:4000/v1/images/generations \
  -H "Authorization: Bearer $LITEGEN_API_KEY" -H "Content-Type: application/json" \
  -d '{
    "model": "openai/gpt-image-2.6-flare",
    "prompt": "a serene mountain landscape at sunset",
    "size": "1024x1024",
    "quality": "high"
  }'
```

The answer has the picture under `data[0]`: a link in `url`, its `width`, `height` and
`content_type`, read from the file itself. Its bytes are there too, in `b64_json`, when
you ask for them (`"response_format": "b64_json"`), and always on a server that keeps
its files on its own disk. `id` names the generation, and `usage.cost_usd` what it cost.

What a request may say depends on the model:

| Field | |
|---|---|
| `size` | Exact pixels, `1536x1024`. |
| `resolution` | The model's output tier, on one scale for every vendor: `0.5K`, `0.75K`, `1K`, `1.5K`, `2K`, `4K`, about that many thousand pixels a side. `1K` unless you say otherwise. Gemini's `imageSize` and the tiers of Kling Image and FLUX 3 are all this. |
| `aspect_ratio` | `16:9`, say, where the model takes shapes rather than sizes. |
| `output_format` | `png`, `webp` or `jpeg`. A model with `lossy_only` has no PNG. |
| `background` | `transparent` or `opaque`, where the model says `supports_transparent_background`. |
| `seed`, `negative_prompt`, `guidance_scale`, `steps`, `style` | Where the model takes them. |
| `extra` | A vendor's own settings that LiteGen has no name for, as the model's `extra_allowlist` lists them. |

`GET /v1/models/{id}` says which of these a model takes and which values, under
`params`; the dashboard's Models page shows the same. One request makes one picture:
`n` above 1 is refused.

### Start from pictures

`reference_images` gives the model something to work from: a picture to change, a
mask, a style to follow.

```bash
curl -X POST http://localhost:4000/v1/images/generations \
  -H "Authorization: Bearer $LITEGEN_API_KEY" -H "Content-Type: application/json" \
  -d '{
    "model": "openai/gpt-image-2.6-flare",
    "prompt": "make it night",
    "reference_images": [{ "type": "url", "value": "https://example.com/street.png", "role": "init" }]
  }'
```

| `type` | `value` |
|---|---|
| `url` | A public `http(s)` address. |
| `base64` | The picture itself. A `data:` URI works too, under `url` as well. |
| `generation` | The id of a picture LiteGen made for you: this is how to change what you just got. (The link to it opens for nobody else while LiteGen runs on your own computer, nor where [links are private](storage-access.md).) |
| `upload` | The id of [a file you sent](uploads.md) from your own machine. |
| `blob` | The name of a part of the request, sent as [multipart](uploads.md#in-the-request-itself). |

`role` says what the picture is for: `init` is the one to change, and a model may have
others (`mask`, `reference`, `style`, `first_frame`, …). `GET /v1/models/{id}` lists
them under `ref_inputs.roles`, with how many it takes of each.

**Change a part only.** On any model that takes a mask or a `region`,
`"preserve_unmasked": true` puts your picture's own pixels back outside the part to
change, so they come back exactly as they were. `feather_px` softens the edge.

### What some models do beside

| The model says | What you send, and what comes back |
|---|---|
| `task: multiview` (`tripo/multiview`) | One `init` picture, and one back for each of `views` (`front`, `left`, `back`, `right`, …), with its `view` and `yaw_deg`: the camera's place around the subject, front 0, left 90, back 180, right 270. Billed once, however many views. |
| `task: background_swap` (`recraft/replace-background`, `fal/bria-replace-background`) | The `init` picture with the background your prompt describes. |
| `supports_background_removal` (`fal/bria-rmbg-3`, `recraft/remove-background`) | Only an `init` picture. It comes back as a PNG without its background. |
| `supports_expand` (`fal/flux-2-pro-outpaint`, `fal/pixelcut-expand`) | `"expand": {"left": 64, "top": 0, "right": 64, "bottom": 128}` makes the `init` picture larger by so many pixels a side. The answer says how large it came back. |
| `native_pixel_art` (`pixellab/pixflux`, `pixellab/pixen`) | Pixel art at its own size. With `"palette": ["#1a1c2c", …]` every pixel has one of these colours where the model says `supports_forced_palette`. Elsewhere (Recraft) they are a hint. |
| `supports_layout` | `layout` places objects and words by boxes, in fractions of the canvas. `layout_kinds` says which: Recraft V3 takes single words, FLUX 3 and 3.1 Image objects and lines of text. |
| `supports_mask_prompt` | `mask_prompt` names the part to change in words. No vendor's model has it today, only `mock/mask-prompt-image`. |

`directions` (a figure in 4 or 8 facings, one picture each, labelled with its
`direction`) is there for vendors to come: today only `mock/pixel-art-image` takes it.

### Select things in a picture

```bash
curl -X POST http://localhost:4000/v1/images/segmentations \
  -H "Authorization: Bearer $LITEGEN_API_KEY" -H "Content-Type: application/json" \
  -d '{
    "model": "fal/sam-3",
    "image": "<base64 PNG, JPEG, WebP or GIF>",
    "prompts": [{ "type": "box", "x": 120, "y": 40, "w": 200, "h": 160 },
                { "type": "point", "x": 210, "y": 90, "label": 0 }]
  }'
```

The answer comes at once: `masks: [{ png_base64, score, box }]`, the best first. Each is
a grayscale PNG of the picture's size, white where it selected something, and `box` is
measured around that. Points and boxes together select one thing (`"label": 0` leaves a
spot out). A text (`{ "type": "text", "text": "visor" }`) selects everything of that
name, and is sent alone. The models for this have `task: segment`, and say which prompts
they take in `segmentation_prompts`: Nano Banana 3 takes one text and gives one mask over
all it names. Billed once a request.

## Make a video

A video takes minutes, so the request answers at once with an id, and you ask for the
result:

```bash
curl -X POST http://localhost:4000/v1/videos/generations \
  -H "Authorization: Bearer $LITEGEN_API_KEY" -H "Content-Type: application/json" \
  -d '{
    "model": "runway/gen4.5",
    "prompt": "a timelapse of clouds over a city",
    "duration_seconds": 5
  }'
# {"id": "litegen-vid-…", "status": "pending", "progress": 0, …}

curl http://localhost:4000/v1/videos/litegen-vid-… -H "Authorization: Bearer $LITEGEN_API_KEY"
# … until "status" is "completed" (then "video_url" is there), "failed" or "cancelled"
```

Ask every few seconds. LiteGen asks the vendor itself every five, whether or not you do.

- **Start from pictures:** `reference_images` with the roles `first_frame`, `last_frame`
  or whatever else the model's `ref_inputs.roles` has.
- **Pictures at a moment of the clip:** a model with `supports_keyframes` (such as
  `pixverse/v5-multi-transition`) takes `keyframe` pictures, each with `time_s`, in
  seconds from the start, and goes through each at its time. `keyframe_timing` says
  whether the times are free (`any`) or evenly spaced (`even`). Bad times are refused
  before anything is billed.
- **Work on a clip you have:** models whose `task` is `extend` or `video_edit` take a
  `source_video` (a generation's id, an [upload](uploads.md), an address or base64).
  `direction` and `duration_seconds` say where and how far to extend it. `retake`
  (`fal/ltx-2.3-retake-video`) makes a window of it anew, with `time_range` and `replace`.
  The finished job's `segments` say which stretches came from your clip and which are new.

### Being told instead of asking

Give the API key a `webhook_url`, and LiteGen posts each finished video, 3D model and
late picture there, signed ([webhooks](management-api.md#key-webhooks)).

### Cancel

```bash
curl -X PATCH http://localhost:4000/v1/generations/litegen-vid-… \
  -H "Authorization: Bearer $LITEGEN_API_KEY" -H "Content-Type: application/json" -d '{"status": "cancelled"}'
```

A job that is cancelled or fails gives back what it was charged, to the key's quota and to
every budget it counted against. So does one whose application is deleted. `vendor_cancelled` in the answer says whether the vendor
stopped too: fal, Replicate, Runway and Alibaba can. Where it goes on, the vendor may
still bill you, so the job keeps counting against
[what the operator lets an organization use](management-api.md#what-the-operator-lets-an-organization-use).

### Pictures that take long

Some picture models run as jobs at their vendor. If one isn't done when LiteGen stops
waiting (two minutes), you get a `504` that names the generation, and nothing is lost:
`GET /v1/images/{id}` answers with the picture once it is done, as the call would have.
To have an id at once instead of waiting, send `Prefer: respond-async`
([async-images.md](async-images.md)).

## What it costs

`POST /v1/images/cost`, `/v1/videos/cost` and `/v1/models3d/cost` take the same body as the
generation and answer its price, without calling a vendor or charging anything:

```bash
curl -X POST http://localhost:4000/v1/videos/cost \
  -H "Authorization: Bearer $LITEGEN_API_KEY" -H "Content-Type: application/json" \
  -d '{"model": "runway/gen4.5", "prompt": "clouds over a city", "duration_seconds": 5}'
# {"total_cost_usd": …}
```

The quote, what is held against a budget while the request runs, and the charge are one
price: the model's `pricing.base_cost_usd`, for its plainest request, changed by its
`pricing.variable_pricing` rules for the one at hand (by the second, the megapixel, the
clip, by quality and so on). The operator's markup, if there is one, is `markup_usd`.

- **Clips you send in:** some vendors bill those too. The quote reads the clip you name.
- **Long prompts:** OpenAI, Google, MiniMax (H3 Image) and some models on fal bill the text
  they are sent. The first 1,000 tokens are in the base price, and the rest is charged at
  the vendor's rate. LiteGen has to price a request before the vendor counts, so it
  estimates: the bytes of the prompt, the negative prompt and a `system_prompt` in `extra`,
  over 4. Up to 4,000 characters of English cost nothing more.
- **Not charged:** what a model spends on thinking, since nothing in a request says how much
  that will be.

## What is refused

A request is checked against its model before anything is billed. With `"strict": true`,
the default, a parameter the model doesn't take, and a field there is no such name for,
are refused with `400 param_unsupported`. The answer names the field, by its path when it
is inside another (`reference_images[0].weight`), and says what to do instead: which parameters
the model has, or where a field that another API has by that name goes here
(`duration_seconds` for `seconds`, `reference_images` for `image_url`). A wrong value is
answered with those the model takes.

With `"strict": false` they are left out instead, and the header
`X-Litegen-Dropped-Params` names them. A wrong value for something the model does take is
refused either way.

A parameter in the query that a route doesn't take is refused too: 400 `unknown_field`, with
those it takes. So a list never brings everything because a filter was misspelt. Passed over are
a name that begins with `_`, which programs add so that nothing on the way answers from its
memory, whatever is added to a link to a file, and what a program written for OpenAI adds to the
routes that OpenAI has too (the list of models, and making and editing pictures).

A vendor's own field that the model passes on (its `extra_allowlist`, such as `user` on
OpenAI's models) may stand at the top of the request, where OpenAI's SDK puts it, as well
as in `extra`.

Errors have one shape and a `code` for each reason: [errors.md](errors.md).

```json
{ "error": { "message": "…", "type": "validation_error", "code": "param_enum_mismatch", "param": "size" } }
```

## Send it again without paying twice

With an `Idempotency-Key` header (up to 255 characters you choose, one for each thing you
want made), a repeat of the same request within 24 hours gets the first one's answer, marked
`Idempotent-Replayed: true`. Nothing is made or billed again. So a program that lost the
connection can simply ask again. (Once the image it was answered with has been deleted, the key
says so: 410 `files_deleted`.) A failure that may pass, and of which the vendor made nothing, isn't kept: the same key
then gets another try. `retryable` in the error says which one it was ([errors.md](errors.md)).

## Your own labels

- **`metadata`** in the body: names and values of your own (text, 1 KB together). They come
  back with the answers, stay with the generation and go out in its webhook
  (`metadata.request.metadata`), and `GET /v1/logs` and `GET /v1/stats` filter by them:
  `?metadata[project]=spring`, or `?metadata.project=spring`.
- **`X-Litegen-Tags: spring,banner`**: spend reports add up by tag
  ([spend](management-api.md#spend)), and `?tag=spring` finds the requests (`GET /v1/logs`)
  and what they made (`GET /v1/generations`).
- **`X-Litegen-End-User: alice`**: which of your customers it was for, with a budget of their
  own if you like ([end users](management-api.md#end-users)). `?end_user=alice` finds
  their requests, and what was made for them.

## Models

`GET /v1/models` lists the models your key may use. `?media_type=image` (`video`, `model3d`),
`?provider=fal` and `?available=true` narrow it, and `?all=true` brings everything the gateway
has. `?supports=transparent_background,image_to_image` leaves those that can do both, by the
names of a model's `capabilities`, and `?task=extend` those that lengthen a clip. Each says:

- `is_available`: whether a request would reach a vendor for you now. `needs_setting` names
  what is missing beside the vendor's key, if something is
  ([which models](provider-config.md#what-a-model-needs-beside-the-key));
- `status`: `active`, `deprecated` or `retired`, with `deprecated_at`, `retires_at` and
  `replaced_by`. From the day after `retires_at` LiteGen refuses the model and names its
  successor;
- its limits, such as `max_reference_images` and `max_duration_seconds`, and its price
  (`pricing.base_cost_usd`). For a clip that is the price of `pricing.default_seconds`, and
  `pricing.usd_per_second` what each second costs, where the length sets the price. These are
  the vendor's prices. Where the gateway adds to them, `pricing.markup_percent` says how much:
  at 20, a request is quoted and charged 1.2 times its price here.

`catalog_version` changes when any of this does. [Every model there is](providers.md), without
asking a server.

## What happened

```bash
curl "http://localhost:4000/v1/logs?status=failed&per_page=50" -H "Authorization: Bearer $LITEGEN_API_KEY"
curl http://localhost:4000/v1/stats -H "Authorization: Bearer $LITEGEN_API_KEY"
```

`GET /v1/logs` has a row for each request, with its model, cost, time and error, and whose
it was: the key, the person, the end user and the tags. (One that litegen refused itself, for a
parameter or a limit, has none: its answer said why.) Any of them narrows it, and so do
the status, the medium, the model, the provider and the time (`from`, `to`); a word that
nothing can match is refused, so an empty list means there is nothing. `?format=csv`
exports it, and `GET /v1/logs/{id}/artifact` has the prompt and the result.
They are kept for good unless `logs.retention_days` says otherwise
([how to bound them](RUNBOOK.md#database-growing-what-grows-and-how-to-bound-it)).
`GET /v1/stats` adds up the last 30 days, or as many as `?days=` says (up to 365).
`GET /v1/generations` lists what was made, with its files (`?status=`, `media_type`, `model`,
`key_id`, `user_id`, `end_user`, `tag`, `from` and `to` narrow that).

Is the server up, and do the vendor keys work: [health checks](deploying.md#health-checks).
