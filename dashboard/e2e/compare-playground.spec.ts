import fs from 'fs';
import { test, expect } from '@playwright/test';
import type { Response } from '@playwright/test';
import { API_BASE, FIXTURE_DATA_URI, authHeaders, chooseModel, feature, generateAndCapture } from './support';

const MASTER_KEY = process.env.PLAYWRIGHT_MASTER_KEY ?? 'test-master-key-please-rotate';

async function authenticate(page: import('@playwright/test').Page) {
  // Master API-key auth. Seed the key into localStorage before any app code runs;
  // TenantContext short-circuits to authenticated when a key is present, so the
  // app shell renders and the SDK sends `Authorization: Bearer <key>` on every call.
  // (Unauthenticated /v1/auth/me returns 401, so the session path would redirect to
  // /login, and signup is closed after the first bootstrap user — this avoids both.)
  await page.addInitScript((key) => {
    localStorage.setItem('litegen_api_key', key);
  }, MASTER_KEY);
}

test('compare mode: unified params from diverse schemas + multi-model generation', async ({ page }) => {
  await authenticate(page);

  await page.goto('/playground');
  await feature('Compare — one panel unified from two models\' schemas');
  await page.getByTestId('pg-mode-compare').click();
  await expect(page.getByTestId('pg-model-picker')).toBeVisible();

  // (A) Unified panel from diverse catalog schemas:
  //   mock/all-params-image → params {quality, size (enum), seed, …}
  //   bfl/flux-pro-1.1      → params {seed, size (freeform)}
  // (was openai/gpt-image-1, and before it openai/dall-e-3 + bfl/flux-pro. OpenAI
  // shut gpt-image-1 down on 2026-10-23 and no carried OpenAI model has an enum
  // `size` beside `quality`, so the mock stands in for that shape.)
  // flux's provider isn't configured here, but GET /v1/models/{id} still serves
  // the schema, so the unified panel builds from it.
  await page.getByTestId('pg-model-mock/all-params-image').locator('input').check();
  // Its provider has no key here, so it waits with the others like it.
  await page.getByTestId('pg-models-more').click();
  await page.getByTestId('pg-model-bfl/flux-pro-1.1').locator('input').check();
  await expect(page.getByTestId('pg-selected-count')).toContainText('2 selected');

  // size is shared by both → "all"; quality only all-params-image.
  await expect(page.getByTestId('pg-param-size-applies')).toContainText('all');
  await expect(page.getByTestId('pg-param-quality-applies')).toContainText('all-params-image');
  // seed has a dedicated control, not a merged row: flux-pro-1.1 declares `seed`, but
  // it must NOT surface as a merged param row (no `pg-param-seed` input nor
  // `pg-param-seed-applies` row) — instead the dedicated `pg-seed` control renders.
  await expect(page.getByTestId('pg-param-seed')).toHaveCount(0);
  await expect(page.getByTestId('pg-param-seed-applies')).toHaveCount(0);
  await expect(page.getByTestId('pg-seed')).toBeVisible();

  // Per-model Request JSON proves buildRequest drops params a model doesn't declare.
  await page.getByTestId('pg-prompt').fill('a red fox');
  const requestsFor = async () => {
    await page.getByTestId('pg-view-requests').click();
    const reqs = JSON.parse(await page.getByTestId('pg-requests-json').innerText());
    return {
      gptImage: reqs.find((r: { modelId: string }) => r.modelId === 'mock/all-params-image').request,
      flux: reqs.find((r: { modelId: string }) => r.modelId === 'bfl/flux-pro-1.1').request,
    };
  };
  // Untouched params are never sent — each model applies its own default
  // rather than one the panel invented.
  let { gptImage, flux } = await requestsFor();
  expect(gptImage.prompt).toBe('a red fox');
  expect('quality' in gptImage).toBe(false);
  expect('size' in gptImage).toBe(false);
  expect('size' in flux).toBe(false);

  // Once set, each param goes only to the models that declare it.
  await page.getByTestId('pg-param-quality').selectOption('hd');
  await page.getByTestId('pg-param-size').selectOption('1024x1024');
  ({ gptImage, flux } = await requestsFor());
  expect(gptImage.quality).toBe('hd'); // all-params-image declares quality
  expect('quality' in flux).toBe(false);  // flux does NOT → dropped
  expect(gptImage.size).toBe('1024x1024');
  expect(flux.size).toBe('1024x1024');

  // "reset" forgets the value: back to the model's default, off the wire.
  await page.getByTestId('pg-param-quality-reset').click();
  ({ gptImage } = await requestsFor());
  expect('quality' in gptImage).toBe(false);

  // (B) Generation with MOCK models (runnable here) → one tile per model with an image.
  await feature('Compare — two models run at once, each tile its own server image');
  await page.getByTestId('pg-model-mock/all-params-image').locator('input').uncheck();
  await page.getByTestId('pg-model-bfl/flux-pro-1.1').locator('input').uncheck();
  await page.getByTestId('pg-model-filter').fill('mock');
  await page.getByTestId('pg-model-mock/visual-image-gen').locator('input').check();
  await page.getByTestId('pg-model-mock/image-gen').locator('input').check();
  await page.getByTestId('pg-view-results').click();

  // One request per model goes over the wire, each answered 200.
  const answers = new Map<string, { wire: { prompt: string }; status: number; body: { model: string; data: Array<{ b64_json?: string; url?: string }> } }>();
  const onResponse = async (r: Response) => {
    if (r.request().method() !== 'POST' || new URL(r.url()).pathname !== '/v1/images/generations') return;
    const wire = r.request().postDataJSON() as { model: string; prompt: string };
    answers.set(wire.model, { wire, status: r.status(), body: await r.json() });
  };
  page.on('response', onResponse);
  await page.getByTestId('pg-generate').click();
  await expect.poll(() => answers.size, { timeout: 30_000 }).toBe(2);
  page.off('response', onResponse);

  for (const model of ['mock/visual-image-gen', 'mock/image-gen']) {
    const answer = answers.get(model)!;
    expect(answer.wire.prompt, 'the shared prompt went to each model').toBe('a red fox');
    expect(answer.status, `${model} answered`).toBe(200);
    expect(answer.body.model).toBe(model);
    const tile = page.getByTestId(`pg-tile-img-${model}`);
    await expect(tile).toBeVisible({ timeout: 30000 });
    // The tile shows that model's own image, and it decodes.
    const shown = (await tile.getAttribute('src'))!;
    const item = answer.body.data[0];
    expect(shown === item.url || shown.endsWith(item.b64_json ?? '\u0000'), `${model}'s tile is its own answer`).toBe(true);
    expect(await tile.evaluate((el: HTMLImageElement) => el.decode().then(() => el.naturalWidth)), `${model}'s image decodes`).toBeGreaterThan(0);
  }
});

test('compare mode: a sub-cent quote and charge show every digit they have', async ({ page }) => {
  await authenticate(page);
  // Every mock model costs $0 or at least half a cent, so the server's real
  // answers come back with a vendor's sub-cent price put in (fal flux-2-klein
  // at 256x256 is $0.00033), which three fixed decimals showed as "$0.000".
  const PRICE = 0.00033;
  await page.route(/\/v1\/images\/cost$/, async route => {
    const response = await route.fetch();
    const body = (await response.json()) as Record<string, unknown>;
    await route.fulfill({ response, json: response.ok() ? { ...body, total_cost_usd: PRICE } : body });
  });
  await page.route(/\/v1\/images\/generations$/, async route => {
    const response = await route.fetch();
    const body = (await response.json()) as { usage?: Record<string, unknown> };
    await route.fulfill({ response, json: response.ok() ? { ...body, usage: { ...body.usage, cost_usd: PRICE } } : body });
  });

  await page.goto('/playground');
  await feature('Compare — the cost preview and the tile show a sub-cent price whole');
  await page.getByTestId('pg-mode-compare').click();
  await page.getByTestId('pg-model-filter').fill('mock');
  await page.getByTestId('pg-model-mock/visual-image-gen').locator('input').check();
  await page.getByTestId('pg-prompt').fill('a red fox');
  await expect(page.getByTestId('pg-cost')).toHaveText('Estimated cost: $0.00033', { timeout: 30_000 });

  await page.getByTestId('pg-view-results').click();
  await page.getByTestId('pg-generate').click();
  const tile = page.getByTestId('pg-tile-mock/visual-image-gen');
  await expect(tile.getByTestId('pg-tile-img-mock/visual-image-gen')).toBeVisible({ timeout: 30_000 });
  await expect(tile.locator('.pg-tile-meta')).toContainText('$0.00033');
});

test('single mode: Generate waits for a model', async ({ page }) => {
  await authenticate(page);
  // Hold the model list back. Until it arrives and its default lands there is
  // no model to send: on a loaded machine a click then asked for model "",
  // and the server answered 404 (2026-11-07).
  let release!: () => void;
  const held = new Promise<void>(resolve => { release = resolve; });
  await page.route(/\/v1\/models(\?.*)?$/, async route => { await held; await route.continue(); });
  await page.goto('/playground');
  await feature('Single mode — Generate waits until a model is chosen');
  await page.getByTestId('playground-prompt').fill('a blue cat');
  await expect(page.getByTestId('playground-generate')).toBeDisabled();
  release();
  const { wire } = await generateAndCapture(page, /^\/v1\/images\/generations$/);
  expect(wire.model).toBe('mock/visual-image-gen');
});

test('single mode still works (regression)', async ({ page }) => {
  await authenticate(page);
  await page.goto('/playground');
  await feature('Single mode — a prompt in, the server\'s image out');
  // Single mode is the default; its original testids must still be present.
  await expect(page.getByTestId('playground-model')).toBeVisible();
  await page.getByTestId('playground-prompt').fill('a blue cat');
  const { wire, answer } = await generateAndCapture(page, /^\/v1\/images\/generations$/);
  expect(wire).toMatchObject({ prompt: 'a blue cat' });
  const b64 = (answer.data as Array<{ b64_json: string }>)[0].b64_json;
  const image = page.getByTestId('playground-image');
  await expect(image).toHaveAttribute('src', `data:image/png;base64,${b64}`);
  expect(await image.evaluate((el: HTMLImageElement) => el.decode().then(() => el.naturalWidth)), 'the PNG decodes').toBeGreaterThan(0);
});

test('single mode: where no model can be used yet, whoever runs the gateway turns on the test models', async ({ page }) => {
  await authenticate(page);
  // A gateway as it is first started: no provider has a key, and the test
  // provider is off. This suite's has it on for the tests beside this one, so
  // the list says that nothing can be used until the switch is pressed.
  let on = false;
  await page.route(/\/v1\/models(\?.*)?$/, async route => {
    const response = await route.fetch();
    const body = (await response.json()) as { data: object[] };
    await route.fulfill({ response, json: on ? body : { ...body, data: body.data.map(m => ({ ...m, is_available: false })) } });
  });
  let sent: unknown;
  await page.route(/\/v1\/admin\/providers\/mock$/, async route => {
    sent = [route.request().method(), route.request().postDataJSON()];
    on = true;
    await route.fulfill({ json: { name: 'mock', enabled: true } });
  });
  await page.goto('/playground');
  await feature('Playground — nothing can be used yet: a provider key, or the free test models');
  const none = page.getByTestId('playground-none');
  await expect(none).toContainText('No model can be used yet');
  await expect(none.getByRole('link', { name: 'Add a provider’s key' })).toHaveAttribute('href', '/gateway?tab=providers');
  await page.getByTestId('playground-tests-on').click();
  await expect(none).toHaveCount(0);
  expect(sent).toEqual(['PATCH', { enabled: true }]);
  await expect(page.getByTestId('playground-model')).toHaveValue('mock/visual-image-gen');
  await page.getByTestId('playground-prompt').fill('a first picture');
  await generateAndCapture(page, /^\/v1\/images\/generations$/);
  await expect(page.getByTestId('playground-image')).toBeVisible();
});

test('what was typed for one model is there to compare others by', async ({ page }) => {
  await authenticate(page);
  await page.goto('/playground');
  await page.getByTestId('playground-prompt').fill('a paper boat');
  await page.getByTestId('pg-mode-compare').click();
  await expect(page.getByTestId('pg-prompt')).toHaveValue('a paper boat');
  await page.getByTestId('pg-prompt').fill('a paper boat at night');
  await page.getByTestId('pg-mode-single').click();
  await expect(page.getByTestId('playground-prompt')).toHaveValue('a paper boat at night');
});

test.describe('Compare: clips, results seen large and kept, and what a run costs', () => {
  test.use({ permissions: ['clipboard-read', 'clipboard-write'] });

  const SPRITE = 'mock/sprite-video'; // makes 2 or 4 seconds
  const CLIP = 'mock/visual-video-gen'; // makes 1 to 5
  const pick = (page: import('@playwright/test').Page, model: string) => page.getByTestId(`pg-model-${model}`).locator('input').check();

  test.beforeEach(async ({ page }) => {
    await authenticate(page);
    await page.goto('/playground');
    await page.getByTestId('pg-mode-compare').click();
  });

  test('two clips and an image side by side, at a length both clips can have', async ({ page }) => {
    await feature('Compare — video models are found by what they make');
    await page.getByTestId('pg-model-filter').fill('video');
    await expect(page.getByTestId('pg-model-mock/image-gen')).toHaveCount(0);
    await pick(page, SPRITE);
    await pick(page, CLIP);
    await expect(page.getByTestId('pg-prompt')).toHaveAttribute('placeholder', 'Describe the clip…');
    // One lists its lengths, the other gives a range: the list, within the range. Left alone, each makes its own.
    await expect(page.getByTestId('pg-param-duration_seconds').locator('option')).toHaveText(['Model default', '2', '4']);
    await page.getByTestId('pg-param-duration_seconds').selectOption('4');
    await page.getByTestId('pg-model-filter').fill('');
    await pick(page, 'mock/visual-image-gen');
    await page.getByTestId('pg-prompt').fill('a square crossing');
    await page.getByTestId('pg-seed').fill('7');
    await expect(page.getByTestId('pg-generate')).toHaveText('Generate 1 image and 2 clips');

    await feature('Compare — each clip polls to its own player');
    const sent: Array<Record<string, unknown>> = [];
    page.on('request', r => { if (r.method() === 'POST' && new URL(r.url()).pathname === '/v1/videos/generations') sent.push(r.postDataJSON() as Record<string, unknown>); });
    await page.getByTestId('pg-generate').click();
    for (const model of [SPRITE, CLIP]) {
      const clip = page.getByTestId(`pg-tile-video-${model}`);
      await expect(clip).toBeVisible({ timeout: 60_000 });
      // The test clips are animated GIFs, which an <img> plays.
      await expect.poll(() => clip.evaluate((el: HTMLImageElement) => el.naturalWidth)).toBeGreaterThan(0);
    }
    expect(sent.map(b => [b.model, b.duration_seconds]).sort()).toEqual([[SPRITE, 4], [CLIP, 4]].sort());
    await expect(page.getByTestId('pg-tile-img-mock/visual-image-gen')).toBeVisible();
    // Kept from the grid at once, or from the large view with its link.
    const fromGrid = page.waitForEvent('download');
    await page.getByTestId('pg-tile-mock/visual-image-gen-download').click();
    expect((await fromGrid).suggestedFilename()).toMatch(/^visual-image-gen-[0-9a-f]{8}\.png$/);

    await feature('Compare — a clip opened large, linked to, saved, and taken on in Single mode');
    await page.getByTestId(`pg-tile-open-${SPRITE}`).click();
    const large = page.getByTestId('large-result');
    await expect(large).toContainText(SPRITE);
    await expect(page.getByTestId('large-result-video')).toBeVisible();
    const link = (await page.getByTestId('large-result-open').getAttribute('href'))!;
    expect(link).toMatch(/^https?:\/\/.+\.gif$/);
    await page.getByTestId('large-result-copy').click();
    expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(link);
    const saving = page.waitForEvent('download');
    await page.getByTestId('large-result-download').click();
    const saved = await saving;
    expect(saved.suggestedFilename()).toMatch(/^sprite-video-[0-9a-f]{8}\.gif$/);
    expect(fs.readFileSync((await saved.path())!).subarray(0, 4).toString('latin1'), 'the clip itself').toBe('GIF8');

    await page.getByTestId('large-result-go-on').click();
    await expect(large).toHaveCount(0);
    await expect(page.getByTestId('playground-model')).toHaveValue(SPRITE);
    await expect(page.getByTestId('playground-prompt')).toHaveValue('a square crossing');
    await expect(page.getByTestId('pg-param-duration_seconds')).toHaveValue('4');
  });

  test('an image opens large by a press on it, and closes with Escape; its seed is said', async ({ page }) => {
    await pick(page, 'mock/all-params-image');
    await page.getByTestId('pg-prompt').fill('a boat');
    await page.getByTestId('pg-seed').fill('7');
    await page.getByTestId('pg-n').fill('2');
    await page.getByTestId('pg-generate').click();
    await expect(page.getByTestId('pg-tile-img-mock/all-params-image')).toHaveCount(2);
    await expect(page.getByTestId('pg-tile-seed-mock/all-params-image'), 'which copy is which').toHaveText(['seed 7', 'seed 8']);
    await page.getByRole('button', { name: 'Open the image of mock/all-params-image large' }).nth(1).click();
    await expect(page.getByTestId('large-result')).toContainText('seed 8');
    const picture = page.getByTestId('large-result-image');
    await expect.poll(() => picture.evaluate((el: HTMLImageElement) => el.clientWidth), 'larger than a tile').toBeGreaterThan(300);
    await page.keyboard.press('Escape');
    await expect(page.getByTestId('large-result')).toHaveCount(0);
  });

  test('lengths that two models don’t share are each one’s own', async ({ page }) => {
    await page.getByTestId('pg-model-filter').fill('video');
    await pick(page, SPRITE);
    await page.getByTestId('pg-param-duration_seconds').selectOption('4');
    await pick(page, 'mock/strict-duration-video'); // makes 5 seconds, no other
    await expect(page.getByTestId('pg-param-duration_seconds')).toBeDisabled();
    await expect(page.getByTestId('pg-param-duration_seconds-apart')).toContainText('no value in common');
    await page.getByTestId('pg-prompt').fill('a boat');
    await page.getByTestId('pg-view-requests').click();
    await expect(page.getByTestId('pg-requests-json')).toContainText('strict-duration-video');
    await expect(page.getByTestId('pg-requests-json'), 'nor is the length picked before sent to one of them').not.toContainText('duration_seconds');
  });

  test('a run over $5 asks first, and one of $5 doesn’t', async ({ page }) => {
    await page.getByTestId('pg-model-filter').fill('expensive-image'); // $5 an image
    await pick(page, 'mock/expensive-image');
    await page.getByTestId('pg-prompt').fill('a crown');
    const made: string[] = [];
    page.on('request', r => { if (r.method() === 'POST' && new URL(r.url()).pathname === '/v1/images/generations') made.push(r.url()); });
    await page.getByTestId('pg-generate').click();
    await expect(page.getByTestId('pg-tile-img-mock/expensive-image')).toBeVisible();
    expect(made).toHaveLength(1);

    await page.getByTestId('pg-n').fill('3');
    // Pressed at once, before the page has shown a price: it is asked for then.
    await page.getByTestId('pg-generate').click();
    const dialog = page.getByTestId('confirm-dialog');
    await expect(dialog).toContainText('Make 3 images for about $15.00?');
    await page.getByTestId('confirm-cancel').click();
    await expect(page.getByTestId('pg-generate')).toBeEnabled();
    expect(made, 'nothing was made').toHaveLength(1);
    await page.getByTestId('pg-generate').click();
    await page.getByTestId('confirm-ok').click();
    await expect.poll(() => made.length).toBe(1 + 3);
  });

  test('a model that lacks a key says so before the run', async ({ page }) => {
    await page.getByTestId('pg-model-filter').fill('kling video');
    await page.getByTestId('pg-provider-kling').click(); // all of theirs
    await expect(page.getByTestId('pg-needs-kling')).toContainText('not usable here yet: there is no kling key');
    await expect(page.getByTestId('pg-needs-kling').getByRole('link')).toHaveAttribute('href', '/gateway?tab=providers&open=kling');
  });
});

test('single mode: a picture and a clip can be opened, saved and linked to', async ({ page, context }) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write']);
  await authenticate(page);
  await page.goto('/playground');
  await page.getByTestId('playground-prompt').fill('a paper boat');
  const { answer } = await generateAndCapture(page, /^\/v1\/images\/generations$/);
  const [{ url, b64_json }] = answer.data as Array<{ url: string; b64_json: string }>;
  await expect(page.getByTestId('playground-said'), 'what it cost, how long it took, and until when it is kept').toHaveText(/^\$0\.00 · \d+(\.\d)? m?s · kept until \w+ \d+(, \d{4})?$/);
  await expect(page.getByTestId('playground-image-open')).toHaveAttribute('href', url);
  await page.getByTestId('playground-image-copy').click();
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(url);
  const saving = page.waitForEvent('download');
  await page.getByTestId('playground-image-download').click();
  const saved = await saving;
  expect(saved.suggestedFilename()).toBe(`visual-image-gen-${String(answer.id).slice('litegen-img-'.length).slice(0, 8)}.png`);
  expect(fs.readFileSync((await saved.path())!).toString('base64'), 'the picture itself').toBe(b64_json);

  // The same request from a program: as one command, to this gateway's address.
  await page.getByTestId('playground-tab-request').click();
  await page.getByTestId('playground-copy-curl').click();
  const command = await page.evaluate(() => navigator.clipboard.readText());
  expect(command).toMatch(/^curl .*https?:\/\/[^ ]+\/v1\/images\/generations/);
  expect(JSON.parse(command.slice(command.indexOf("-d '") + 4, command.lastIndexOf("'")))).toMatchObject({ model: 'mock/visual-image-gen', prompt: 'a paper boat' });

  await chooseModel(page, 'mock/visual-video-gen');
  const run = await generateAndCapture(page, /^\/v1\/videos\/generations$/, /^\/v1\/videos\/[^/]+$/);
  await expect(page.getByTestId('playground-video-open')).toHaveAttribute('href', run.done!.video_url as string);

  // Where every generation is listed, too.
  await page.goto('/generations');
  await page.getByTestId(`gen-expand-${answer.id}`).click();
  await expect(page.getByTestId(`gen-media-${answer.id}-open`)).toHaveAttribute('href', url);
  await expect(page.getByTestId(`gen-media-${answer.id}-download`)).toBeVisible();
  // And in the log, whose own copy of a large picture is cut: the file that is kept.
  await page.goto(`/logs?log=${answer.id}`);
  await page.getByTestId('trace-tab-visual').click();
  await expect(page.getByTestId('trace-visual-open')).toHaveAttribute('href', url);
});

test('a logged request opens in the Playground as it was asked for, to be made again or changed', async ({ page, request }) => {
  await feature('Playground — a request from the log, back in the form');
  const made = async (route: string, body: object) => {
    const answer = await request.post(`${API_BASE}/v1/${route}/generations`, { headers: authHeaders, data: body });
    expect(answer.ok(), await answer.text()).toBe(true);
    return ((await answer.json()) as { id: string }).id;
  };
  const image = { model: 'mock/all-params-image', prompt: 'a red fox', negative_prompt: 'snow', seed: 7, quality: 'hd', size: '1024x1024', strict: true };
  const id = await made('images', image);
  await authenticate(page);
  await page.goto(`/playground?request=${id}`);
  await expect(page.getByTestId('playground-request')).toContainText(id);
  await expect(page.getByTestId('playground-model')).toHaveValue('mock/all-params-image');
  await expect(page.getByTestId('playground-prompt')).toHaveValue('a red fox');
  await expect(page.getByTestId('pg-param-quality')).toHaveValue('hd');
  const { wire } = await generateAndCapture(page, /^\/v1\/images\/generations$/);
  expect(wire, 'made again: the same request').toEqual(image);

  // On another model, which is then in the address beside the request.
  await chooseModel(page, 'mock/visual-image-gen');
  await expect(page.getByTestId('playground-prompt')).toHaveValue('a red fox');
  await page.reload();
  await expect(page.getByTestId('playground-model')).toHaveValue('mock/visual-image-gen');
  await expect(page.getByTestId('playground-prompt')).toHaveValue('a red fox');

  // A picture that was sent itself isn't kept: that is said, not left out in silence.
  const inline = await made('images', { model: 'mock/region-image', prompt: 'a key', reference_images: [{ type: 'base64', value: FIXTURE_DATA_URI, role: 'init' }], region: { x: 1, y: 1, w: 50, h: 50 } });
  await page.goto(`/playground?request=${inline}`);
  await expect(page.getByTestId('playground-request')).toContainText('add it again before you generate');

  await page.goto('/playground?request=litegen-img-no-such-request');
  await expect(page.getByTestId('playground-request-error')).toBeVisible();
  await expect(page.getByTestId('playground-model'), 'the page works all the same').toHaveValue('mock/visual-image-gen');
});
