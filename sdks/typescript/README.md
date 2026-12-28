# @litegen/sdk

First-party TypeScript/JavaScript SDK for **[LiteGen](https://litegen.ai)** — one API for every AI image, video & 3D generation model. Bring your own provider keys, or use a hosted LiteGen instance, and call dozens of image, video and 3D models through a single typed client.

## Install

The package isn't on npm yet. Until it is, build it from the repository:

```bash
git clone --depth 1 https://github.com/visgotti/litegen
(cd litegen/sdks/typescript && npm ci && npm run build && npm pack)
npm install ./litegen/sdks/typescript/litegen-sdk-0.1.0.tgz
```

It runs on Node 18 and later, Bun, Deno, edge runtimes and in browsers, as ESM or CommonJS, and depends on nothing. A page at another address than LiteGen's may call it once the server's `LITEGEN_CORS_ORIGINS` names the page's origin.

## Quick start

```ts
import { LiteGenClient } from '@litegen/sdk';

const litegen = new LiteGenClient({
  baseUrl: 'http://localhost:4000',    // your LiteGen; LITEGEN_BASE_URL when left out
  apiKey: process.env.LITEGEN_API_KEY, // a sk_live_… key; read from there when left out too
});

// An image: the answer holds it.
const image = await litegen.images.generate({
  model: 'openai/gpt-image-2.6-flare',
  prompt: 'a red panda coding at night, cinematic lighting',
});
console.log(image.data[0]?.url);

// A video is a job. Await it for the finished clip…
const video = await litegen.videos.generate({
  model: 'runway/gen4.5',
  prompt: 'a timelapse of a city skyline at dusk',
});
console.log(video.status, video.video_url ?? video.error);

// …or go through it to see how far it is.
for await (const update of litegen.videos.generate({ model: 'runway/gen4.5', prompt: '…' })) {
  console.log(update.status, update.progress);
}
```

A job is sent when you first use it: the call alone, neither awaited nor gone through, starts nothing. To start one and leave it, see [Webhooks](#webhooks).

`litegen.models.list({ available: true })` lists the models that work on your LiteGen, and `litegen.images.estimateCost({ … })` prices a request without running it.

## What comes next

**Save the file.** Your LiteGen key is enough, also where the links are private:

```ts
import { writeFile } from 'node:fs/promises';

const file = await litegen.generations.downloadAsset(image.id, 0); // a Blob
await writeFile('panda.png', Buffer.from(await file.arrayBuffer()));
```

**Edit a picture of your own.** Send it first, then name it as the `init` image:

```ts
import { readFile } from 'node:fs/promises';

const photo = await litegen.uploads.send(await readFile('photo.png')); // in a browser, a File
const edited = await litegen.images.generate({
  model: 'openai/gpt-image-2.6-flare',
  prompt: 'make it night',
  reference_images: [{ ...photo.reference, role: 'init' }],
});
```

A picture that LiteGen made is named by its id, `{ type: 'generation', value: image.id, role: 'init' }`, and not by its link, which on your own computer nobody else can open.

**Say which of your customers it is for.** Their budget, block and spend count only the requests that name them. Setting a customer up, and reading what each has spent, takes a key with the `admin` scope, or the master key; your app's own key makes the pictures:

```ts
const admin = new LiteGenClient({ apiKey: process.env.LITEGEN_ADMIN_KEY });
await admin.endUsers.create({ id: 'customer-42', limits: { max_budget_usd: 5, budget_duration: '30d' } });

await litegen.images.generate(
  { model: 'openai/gpt-image-2.6-flare', prompt: 'a birthday card' },
  { endUser: 'customer-42', tags: ['cards'] },
); // 402 budget_exceeded once the $5 of these 30 days are spent
const spend = await admin.spend.report({ groupBy: 'end_user' });
```

**Try again when it fails for the moment.** A rate limit, a full server, a deploy that cuts the connection:

```ts
const steady = new LiteGenClient({ maxRetries: 4 });
```

Reads are sent again by themselves, twice at most. With `maxRetries`, so is what costs money: the client gives all tries of a request one `Idempotency-Key`, so it is made and billed once, and a try cut off in the middle is answered with what the server made of it. It waits as long as the server's `Retry-After` says. A key you make yourself (`idempotencyKey`) does the same across a restart of your program.

**Don't wait for a slow image.** Some vendors run images as jobs. On a platform that cuts long requests, take the id and come back for it:

```ts
import { isAccepted } from '@litegen/sdk';

const answer = await litegen.images.submit({ model: 'bfl/flux-pro-1.1', prompt: 'a lighthouse' });
const lighthouse = isAccepted(answer) ? await litegen.images.waitForCompletion(answer.id) : answer;
console.log(lighthouse.data[0]?.url);
```

**Go through all of a list.** Awaited, a list is one page. Gone through, it is every row, page after page:

```ts
for await (const generation of litegen.generations.list({ per_page: 100 })) {
  console.log(generation.id, generation.status, generation.cost_usd);
}
```

**Test your app without a vendor.** Start LiteGen with an empty `LITEGEN__PROVIDERS__MOCK__API_KEY=` in its environment, and these models answer for nothing: `mock/visual-image-gen` (a picture), `mock/visual-video-gen` (a clip), `mock/mesh-3d` (a mesh), `mock/fail-3d` (a job that fails) and, with `wait=60000` in the prompt, `mock/rate-limited-image` (a 429 the first time, a picture the next).

The client also manages keys, organizations, applications, members, budgets and the gateway itself: `litegen.keys`, `orgs`, `apps`, `limits`, `admin` and so on, all typed.

## 3D models

3D generation is always async: `models3d.generate` returns a job that is awaitable (the final state) and async-iterable (progress updates), like `videos.generate`.

```ts
// Text-to-3D. Every format in `output_formats` is guaranteed on a completed job.
const mesh = await litegen.models3d.generate({
  model: 'fal/hyper3d-rodin',
  prompt: 'a weathered bronze statue of a fox',
  output_formats: ['glb', 'obj'],
});
if (mesh.status === 'completed') {
  const glb = mesh.assets?.find((a) => a.kind === 'mesh' && a.format === 'glb');
}

// Image-to-3D: the image goes in `reference_images` under the `init` role.
// Image-only models such as fal/trellis take no prompt.
for await (const update of litegen.models3d.generate({
  model: 'fal/trellis',
  reference_images: [{ type: 'url', value: 'https://example.com/chair.png', role: 'init' }],
})) {
  console.log(`${update.status} — ${update.progress}%`);
}
```

- **What a model accepts:** `litegen.models.get(id)` returns its params with their allowed values, its reference-image roles (`init`, or `view-front` / `view-back` / … for multiview) and its prompt rule (`prompt.max_length === 0` means it takes none). `litegen_params` beside `params` holds the fields litegen applies itself (`ground`, `center`, `height_m`), with their bounds. `litegen.models.list({ media_type: 'model3d' })` lists the 3D catalog.
- **Formats:** `output_formats` is typed with `Model3dFormat`, the full container vocabulary. What one model can deliver is its `params.output_formats.enum_values`; the containers litegen converts locally are its `derivable_values`, and any subset of those costs one provider job — so `max_items` counts provider jobs, not files. Read both from `models.get(id)` rather than hard-coding them: they grow as litegen learns new containers.
- **Lax mode:** with `strict: false` the server drops what strict mode refuses (params the model does not take, and fields the request has no such name for, one inside an object by its path, such as `animations[0].duration`) instead of rejecting the request; `await job.droppedParams` lists them: at most 32 names, then a last `+N more` counting the rest.
- **Converting a mesh you already have:** `litegen.models3d.convert(bytes, { from: 'glb', to: 'stl' })` returns `{ blob, format, filename, losses }` — a standalone utility, nothing generated or billed. `losses` names what the target container could not keep (e.g. `uvs`). `litegen.models3d.convertFormats()` lists the containers it handles and its size cap. Pass `package: 'zip'` to get a zip holding the file and whatever goes beside it (an OBJ's `.mtl` and textures); the SDK hands it back unopened.
- **Polling and cancelling:** a poll waits up to `JOB_DEFAULT_TIMEOUT_MS` (2 hours 5 minutes) by default, past the 2 hours after which the server fails a job itself; pass `{ timeoutMs }` to change it. It reads the job's state every 2 seconds at first and less often the longer the job runs, at most 10 seconds apart; `{ intervalMs }` sets a pace of your own. Cancel a pending job with `litegen.generations.cancel(id)`: it resolves to the row as settled (a cancelled job is refunded) and `vendor_cancelled`, whether the vendor took the cancel.
- **Waiting with a read-only key:** a video or 3D job's polls (awaiting or iterating the job, `videos.waitForCompletion`, `videos.poll`, `models3d.waitForCompletion`, `models3d.poll`) read its status route, `GET /v1/videos/{id}` or `GET /v1/models3d/{id}`. That route takes the `generate` scope, because a status read can move the job on. A key without it gets 403 `forbidden_scope` on the first poll: a Read-only key, or any key whose owner is a Viewer. Such a key waits with `litegen.generations.waitForCompletion(id)`, which reads the job's row (`GET /v1/generations/{id}`, a `Generation`) while the server's own poller moves the job on.

See [`examples/generate-3d.ts`](./examples/generate-3d.ts).

## Timeouts, headers and errors

- **Timeouts:** a request waits up to `DEFAULT_TIMEOUT_MS` (11.5 minutes) unless `timeoutMs` says otherwise, its answer read to the end: a synchronous call can take three vendor attempts of up to 120 s each, after fetching a 3D operation's URL source for up to 300 s. For a file being downloaded (`generations.downloadAsset` and `downloadSigned`, `logs.exportCsv`, `audit.exportCsv`) `timeoutMs` is the longest silence instead, before the first byte or between two pieces, so a large file takes as long as it needs. Node's own `fetch` gives up after 300 s; the client lifts that for its requests. A `fetch` you pass in yourself keeps its own limits.
- **For one call:** `images.generate`, `submit` and `segment`, `videos.generate`, `models3d.generate` and `estimateCost` take `timeoutMs`, `headers`, `maxRetries` and `signal` of their own. For a job `timeoutMs` is how long to wait for it, and `requestTimeoutMs` how long each of its requests may take.
- **Errors:** a non-2xx answer throws `LiteGenAPIError` with its `status`, `code`, `param`, `retryable` and `retryAfterMs`. `retryable` says whether the same request may work later: true for a rate limit, a server at capacity, a vendor's 5xx or a 503 `circuit_open` (the model keeps failing at its vendors, so litegen leaves them alone for a moment), false for a vendor's refusal, and `undefined` where the server doesn't say, as when it refuses a request before any vendor is asked (a wrong key, a wrong model, a bad value). So only `true` means that it is worth sending again. `LiteGenConnectionError` is a server that isn't there or a connection that was cut, `LiteGenTimeoutError` a request that took longer than it may, `LiteGenPollingTimeoutError` a wait that ran out. All are `LiteGenError`s, and so is an address that answers and isn't the API's, such as the dashboard's.
- **Cut off in the middle:** what is billed may be made all the same when the connection breaks or a proxy gives up first, and the error says so. Look for it with `litegen.logs.list()` before you send it again, or let `maxRetries` do that for you.
- **Finding a failure again:** `err.requestId` is in every line the server logged about the request, and `err.generationId` is its row, `litegen.logs.get(err.generationId)`, when it came as far as a vendor. On an image's 504 `vendor_timeout` that is the picture still to come: `litegen.images.waitForCompletion(err.generationId)`.
- **Response headers:** `onResponse` in the client options sees every response, errors included; `readResponseMeta(headers)` reads litegen's (`droppedParams`, `rateLimit`, `idempotentReplayed`, `retryAfterMs`, `requestId`). A `LiteGenAPIError` carries its response's `headers`. Quotes (`estimateCost`), `images.segment` and image generations name what lax mode dropped there, in the same header.
- **Rate limits:** a key's own `rpm_limit` counts every request made with it, except those that ask how a job is doing. They have a bound of their own, ten times as high, so waiting for jobs doesn't use up what new ones need. `litegen.limits.mine()` tells a key all that limits it: its own quota, what it has spent and its requests a minute (`key`), and the budgets of its organization, application and person (`data`).
- **Metadata:** send `metadata` (a string map, at most 1 KB) with any generation; it is echoed on every answer, and `logs.list({ metadata })` / `stats.get({ metadata })` split logs and spend by it. `stats.get` counts the last 30 days unless you give it `days` (1 to 365), so pass `{ metadata, days: 365 }` for a project older than that; its `since` says from when it counted.

## Webhooks

Give your key a `webhook_url`, and LiteGen posts every video, 3D model and late picture there once it is done. Then you only have to start the job. Its `submitted` sends it, and answers with its id as soon as LiteGen has it:

```ts
const { id } = await litegen.videos.generate({ model: 'runway/gen4.5', prompt: 'a timelapse of a city skyline at dusk' }).submitted;
```

Without `await`, or without `submitted`, nothing is sent, and no webhook comes.

Anyone who learns the `webhook_url` can post to it too, so check that a webhook comes from litegen before you trust it. `verifyWebhook(body, signature, apiKey)` says whether it was signed for your key. Give it the raw request body, before anything parses it, and the `X-Litegen-Signature` header:

```ts
import { verifyWebhook } from '@litegen/sdk';

app.post('/litegen-webhook', express.raw({ type: '*/*' }), async (req, res, next) => {
  try {
    if (!(await verifyWebhook(req.body, req.header('X-Litegen-Signature'), process.env.LITEGEN_API_KEY!))) {
      return res.sendStatus(401);
    }
    const generation = JSON.parse(req.body.toString());
    res.sendStatus(204);
  } catch (err) {
    next(err); // Express 4 doesn't catch an async handler's error, and Node would end the process.
  }
});
```

A JSON parser in front of this route leaves nothing to verify: after `app.use(express.json())`, `req.body` is an object, and `verifyWebhook` answers `false` to genuine webhooks too. Put the route before it. The answer is `false` as well for anything else that isn't text or bytes, and when the API key you pass is empty.

Every attempt of one delivery carries the same `X-Litegen-Delivery-Id`: drop a repeat by that id. `litegen.keys.listWebhookDeliveries(keyId)` lists what was sent.

## Versions

The package follows semantic versioning, and [CHANGELOG.md](./CHANGELOG.md) lists every release. `VERSION` is the version you have.

## Authentication

- **API key** (server-side): pass `apiKey` (a `sk_live_…` secret), or set `LITEGEN_API_KEY` — sent as `Authorization: Bearer …`.
- **Session** (browser dashboards): omit `apiKey` and the client uses cookie-based sessions with CSRF handling. A client that is given a session (`getCsrfToken`, `getAuthToken` or a `litegen_session` cookie) reads no key from the environment.
- **A person's routes** (`auth.me`, `account`, `orgs.list` and `orgs.create`) take a session. The rest of `orgs`, `apps` and `users`, but for the limits, takes a session or the master key. An API key gets a 403 `session_required` in both, whatever its scopes: it belongs to an organization, so nobody was signed out.
- **Who you are:** `client.auth.me()` returns the signed-in person (`MeResponse`): each organization they belong to with their `role` there and the `permissions` it holds (`org:write`, `generation:create`, …), worked out as the server checks every request, and the `active_org` and `active_app` the request acts in. The deployment's own permissions (`system:config`, `cache:clear`, `user:read:any`, …) are listed only for a single-tenant deployment's default organization. Offer what `permissions` lists; the server still checks each call.

## Links

- Website: https://litegen.ai
- Issues: https://github.com/visgotti/litegen/issues

## License

MIT
