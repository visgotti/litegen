import { test, expect } from '@playwright/test';
import { DASHBOARD, chooseModel, doubleClick, failing, hold, listing, newMember, newOwner, press, sent, type Listed } from './support';

// The Playground (playwright.multitenant.config.ts): files from this
// computer, how many images a Compare run makes, what is said when something
// can't be read, and the runs it remembers.

const png = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==', 'base64');

test('Compare makes the number of images typed, never more than four', async ({ page }) => {
  await newOwner(page, 'Count Co');
  await page.goto('/playground');
  await page.getByTestId('pg-mode-compare').click();
  await page.getByTestId('pg-model-mock/image-gen').locator('input').check();
  await page.getByTestId('pg-prompt').fill('a boat');
  const n = page.getByTestId('pg-n');
  await n.click();
  await page.keyboard.press('End');
  await page.keyboard.press('Backspace');
  await page.keyboard.type('3');
  await expect(n, 'typed over the 1, not beside it').toHaveValue('3');
  await expect(page.getByTestId('pg-generate')).toContainText('3 images');
  const posts = sent(page, ['POST'], /^\/v1\/images\/generations$/);
  await page.getByTestId('pg-generate').click();
  await expect.poll(() => posts.length).toBe(3);
  await expect(page.getByTestId('pg-cancel')).toHaveCount(0);

  await n.fill('13');
  await expect(page.getByTestId('pg-generate'), 'four at most').toContainText('4 images');
  await page.getByTestId('pg-generate').click();
  await expect.poll(() => posts.length).toBe(3 + 4);
  await expect(page.getByTestId('pg-cancel')).toHaveCount(0);
  await page.waitForTimeout(500);
  expect(posts).toHaveLength(3 + 4);
});

test('a reference image from this computer is uploaded once, and named in the request', async ({ page }) => {
  const owner = await newOwner(page, 'Upload Co');
  const { data } = await owner.call<{ data: Array<{ id: string; provider: string; capabilities: Record<string, unknown> }> }>('GET', '/v1/models?all=true');
  const model = data.find(m => m.provider === 'mock' && m.capabilities.supports_image_to_image);
  expect(model, 'a mock model that takes an input image').toBeTruthy();
  await page.goto('/playground');
  await chooseModel(page, model!.id);
  await page.getByTestId('playground-prompt').fill('make it night');
  const uploads = sent(page, ['PUT'], /^\/v1\/uploads\//);
  await page.getByTestId('pg-ref-init-file').setInputFiles({ name: 'photo.png', mimeType: 'image/png', buffer: png });
  await expect(page.getByTestId('pg-ref-init-item-0')).toHaveText('photo.png');
  expect(uploads).toHaveLength(1);
  const run = page.waitForRequest(r => r.method() === 'POST' && new URL(r.url()).pathname === '/v1/images/generations');
  await page.getByTestId('playground-generate').click();
  const body = (await run).postDataJSON() as { reference_images: Array<{ type: string; value: string; role: string }> };
  expect(body.reference_images).toMatchObject([{ type: 'upload', role: 'init' }]);
  expect(JSON.stringify(body).length, 'no megabytes of base64').toBeLessThan(1000);
  // History keeps the reference, so the run can be made again.
  await page.getByTestId('playground-history-row-0').click();
  await expect(page.getByTestId('pg-ref-init-item-0')).toHaveText('photo.png');
  const again = page.waitForRequest(r => r.method() === 'POST' && new URL(r.url()).pathname === '/v1/images/generations');
  await page.getByTestId('playground-history-resubmit-0').click();
  expect((await again).postDataJSON()).toEqual(body);
  expect(uploads, 'the file went once').toHaveLength(1);
});

test('Generate waits for a file still on its way, and a refused file is said where it was picked', async ({ page }) => {
  await newOwner(page, 'Waiting Co');
  let arrive = () => {};
  const held = new Promise<void>(resolve => { arrive = resolve; });
  await page.route(u => u.pathname.startsWith('/v1/uploads/'), async route => { await held; await route.continue(); });
  await page.goto('/playground');
  await chooseModel(page, 'mock/region-image');
  await page.getByTestId('playground-prompt').fill('a brass key');
  await page.getByTestId('pg-ref-init-file').setInputFiles({ name: 'photo.png', mimeType: 'image/png', buffer: png });
  await expect(page.getByTestId('pg-ref-init-item-0')).toContainText('sending');
  await expect(page.getByTestId('playground-problems')).toContainText('photo.png is still being sent');
  await expect(page.getByTestId('playground-generate')).toBeDisabled();
  arrive();
  await expect(page.getByTestId('pg-ref-init-item-0')).toHaveText('photo.png');
  await expect(page.getByTestId('playground-problems')).toHaveCount(0);

  // A phone's photo, which no model reads: the server says so, and how to convert it.
  await page.getByTestId('pg-ref-init-remove-0').click();
  const heic = Buffer.concat([Buffer.from([0, 0, 0, 24]), Buffer.from('ftypheic'), Buffer.alloc(64)]);
  await page.getByTestId('pg-ref-init-file').setInputFiles({ name: 'IMG_1.HEIC', mimeType: 'image/heic', buffer: heic });
  await expect(page.getByTestId('pg-ref-init-error')).toContainText('HEIC');
  await expect(page.getByTestId('pg-ref-init-item-0')).toHaveCount(0);
});

test('a file button shows that the keyboard is on it', async ({ page }) => {
  await newOwner(page, 'Tab Co');
  await page.goto('/playground');
  await chooseModel(page, 'mock/region-image');
  await page.getByTestId('pg-ref-init-url').focus();
  await page.keyboard.press('Tab');
  const file = page.getByTestId('pg-ref-init-file');
  await expect(file).toBeFocused();
  await expect(file.locator('..'), 'the input is see-through: its label shows the focus').toHaveCSS('outline-style', 'solid');
});

test('a source mesh can be a file from this computer', async ({ page }) => {
  const owner = await newOwner(page, 'Mesh Co');
  // A finished mesh of this org's, downloaded and sent back as a file.
  const job = await owner.call<{ id: string }>('POST', '/v1/models3d/generations', { model: 'mock/mesh-3d', prompt: 'a cube' });
  await expect.poll(async () => (await owner.call<{ status: string }>('GET', `/v1/models3d/${job.id}`)).status, { timeout: 20_000 }).toBe('completed');
  const glb = await (await page.request.get(`/v1/generations/${job.id}/assets/0`)).body();

  await page.goto('/playground');
  await chooseModel(page, 'mock/remesh-3d'); // it needs a mesh, and nothing else
  const source = page.locator('[data-testid$="source_model-type"]');
  await source.selectOption('upload');
  await page.locator('[data-testid$="source_model-file"]').setInputFiles({ name: 'cube.glb', mimeType: 'model/gltf-binary', buffer: glb });
  await expect(page.locator('[data-testid$="source_model-uploaded"]')).toContainText('cube.glb');
  await page.getByTestId('playground-tab-request').click();
  const run = page.waitForRequest(r => r.method() === 'POST' && new URL(r.url()).pathname === '/v1/models3d/generations');
  await page.getByTestId('playground-generate').click();
  expect((await run).postDataJSON()).toMatchObject({ source_model: { type: 'upload', format: 'glb' } });
});

test('a model list or a schema that could not be read is said, and can be read again', async ({ page }) => {
  await newOwner(page, 'Unread Co');
  const mendList = await failing(page, /^\/v1\/models$/);
  await page.goto('/playground');
  await expect(page.getByTestId('playground-models-error')).toContainText('the database is away');
  await expect(page.getByTestId('playground-generate')).toBeDisabled();
  mendList();
  await page.getByTestId('playground-models-error-retry').click();
  await expect(page.getByTestId('playground-model')).toHaveValue('mock/visual-image-gen');

  // Compare: the model whose schema is missing is named, and not counted.
  const mendSchema = await failing(page, /^\/v1\/models\/mock(%2F|\/)image-gen$/);
  await page.getByTestId('pg-mode-compare').click();
  await page.getByTestId('pg-model-mock/visual-image-gen').locator('input').check();
  await page.getByTestId('pg-model-mock/image-gen').locator('input').check();
  await expect(page.getByTestId('pg-schemas-error')).toContainText('mock/image-gen');
  await expect(page.getByTestId('pg-generate')).toHaveText('Generate 1 image');
  mendSchema();
  await page.getByTestId('pg-schemas-error-retry').click();
  await expect(page.getByTestId('pg-schemas-error')).toHaveCount(0);
  await expect(page.getByTestId('pg-generate')).toHaveText('Generate 2 images');
});

test('a run is cancelled on the server from either mode, and a rerun leaves the other tiles', async ({ page }) => {
  await newOwner(page, 'Cancel Co');
  await page.goto('/playground');
  await chooseModel(page, 'mock/held-video');
  await page.getByTestId('playground-prompt').fill('a boat');
  const taken = page.waitForResponse(r => r.request().method() === 'POST' && new URL(r.url()).pathname === '/v1/videos/generations');
  await page.getByTestId('playground-generate').click();
  const { id } = (await (await taken).json()) as { id: string };
  const cancelled = page.waitForResponse(r => r.request().method() === 'PATCH' && r.url().includes(`/v1/generations/${id}`));
  await page.getByTestId('playground-cancel').click();
  expect(((await (await cancelled).json()) as { status: string }).status).toBe('cancelled');
  await expect(page.getByTestId('playground-generate')).toHaveText('Generate');
  await expect(page.getByTestId('playground-error'), 'what they asked for is no error').toHaveCount(0);

  await page.getByTestId('pg-mode-compare').click();
  for (const model of ['mock/visual-image-gen', 'mock/image-gen']) await page.getByTestId(`pg-model-${model}`).locator('input').check();
  await page.getByTestId('pg-prompt').fill('a boat');
  await page.getByTestId('pg-generate').click();
  for (const model of ['mock/visual-image-gen', 'mock/image-gen']) await expect(page.getByTestId(`pg-tile-img-${model}`)).toBeVisible();
  const made = sent(page, ['POST'], /^\/v1\/images\/generations$/);
  await page.getByTestId('pg-tile-rerun-mock/image-gen').click();
  await expect.poll(() => made.length).toBe(1);
  await expect(page.getByTestId('pg-tile-img-mock/image-gen')).toBeVisible();
  await expect(page.getByTestId('pg-tile-img-mock/visual-image-gen'), 'the other result stays').toBeVisible();
});

test('a cancel that comes too late says so, in either mode: what it was for is made, and billed', async ({ page }) => {
  await newOwner(page, 'Late Cancel Co');
  // As the server answers while it fetches what the vendor has finished.
  await page.route('**/v1/generations/*', route => (route.request().method() === 'PATCH'
    ? route.fulfill({ status: 409, json: { error: { code: 'generation_finishing', type: 'conflict', message: 'It has finished, and its result is being fetched' } } })
    : route.fallback()));
  const TOO_LATE = 'It had ended before the cancel arrived: what it made and what it cost are listed under Generations.';
  const stage = page.locator('.stage');
  await page.goto('/playground');
  await chooseModel(page, 'mock/held-video');
  await page.getByTestId('playground-prompt').fill('a flag in the wind');
  await page.getByTestId('playground-generate').click();
  await expect(stage).toContainText('50%');
  await page.getByTestId('playground-cancel').click();
  await expect(stage).toHaveText(TOO_LATE);

  await page.getByTestId('pg-mode-compare').click();
  await page.getByTestId('pg-model-mock/held-video').locator('input').check();
  await page.getByTestId('pg-prompt').fill('a flag in the wind');
  await page.getByTestId('pg-generate').click();
  await expect(page.getByTestId('pg-tile-mock/held-video')).toContainText('50%');
  await page.getByTestId('pg-cancel').click();
  await expect(page.getByTestId('pg-tile-error-mock/held-video')).toHaveText(`⚠ ${TOO_LATE}`);
});

test('Cancel on an image or a segmentation says that it is still being made and billed, and where it will be', async ({ page }) => {
  const owner = await newOwner(page, 'Still Co');
  const answers = [await hold(page, /^\/v1\/images\/generations$/, 'POST'), await hold(page, /^\/v1\/images\/segmentations$/, 'POST')];
  const result = page.locator('.stage');
  await page.goto('/playground');
  await chooseModel(page, 'mock/visual-image-gen');
  await page.getByTestId('playground-prompt').fill('a boat');
  await page.getByTestId('playground-generate').click();
  await page.getByTestId('playground-cancel').click();
  await expect(result).toContainText('still being made and billed');
  await expect(result).toContainText('Generations');
  await expect(page.getByTestId('playground-generate')).toHaveText('Generate');

  await chooseModel(page, 'mock/segment-image');
  await page.getByTestId('pg-ref-image-file').setInputFiles({ name: 'photo.png', mimeType: 'image/png', buffer: png });
  await page.getByTestId('pg-param-prompts-add').click();
  await page.getByTestId('pg-param-prompts-type-0').selectOption('text');
  await page.getByTestId('pg-param-prompts-text-0').fill('the square');
  await page.getByTestId('playground-generate').click();
  await page.getByTestId('playground-cancel').click();
  await expect(result).toContainText('still being made and billed');
  await expect(result).toContainText('Logs');

  // Compare: four requests at once, so one of the images was never asked for. The 3D job is cancelled on the server.
  await page.getByTestId('pg-mode-compare').click();
  for (const model of ['mock/mesh-3d', 'mock/image-gen']) await page.getByTestId(`pg-model-${model}`).locator('input').check();
  await page.getByTestId('pg-prompt').fill('a kite');
  await page.getByTestId('pg-n').fill('4');
  await page.getByTestId('pg-generate').click();
  await expect(page.getByTestId('pg-tile-progress-mock/mesh-3d')).toBeVisible();
  await page.getByTestId('pg-cancel').click();
  await expect(page.getByTestId('pg-tile-error-mock/mesh-3d')).toHaveText('⚠ cancelled');
  const images = page.getByTestId('pg-tile-error-mock/image-gen');
  await expect(images).toHaveCount(4);
  await expect(images.filter({ hasText: /still being made and billed.+Generations/ })).toHaveCount(3);
  await expect(images.filter({ hasText: /^⚠ cancelled$/ })).toHaveCount(1);

  // Where the page says they are: the four images under Generations, the segmentation under Logs.
  answers.forEach(answer => answer());
  const made = async () => (await owner.call<{ data: Array<{ media_type: string; status: string }> }>('GET', '/v1/generations')).data.map(g => `${g.media_type} ${g.status}`).sort();
  await expect.poll(made).toEqual([...Array<string>(4).fill('image completed'), 'model3d cancelled']);
  const { data: logs } = await owner.call<{ data: Array<{ id: string }> }>('GET', '/v1/logs');
  expect(logs.filter(l => l.id.startsWith('litegen-seg-'))).toHaveLength(1);
});

test('Generate waits for what the chosen model takes, and is held back while that could not be read', async ({ page }) => {
  await newOwner(page, 'Reading Co');
  const choose = (model: string) => chooseModel(page, model);
  const generate = page.getByTestId('playground-generate');
  await page.goto('/playground');
  await choose('mock/region-image');
  await page.getByTestId('playground-prompt').fill('make it night');
  await page.getByTestId('pg-ref-init-file').setInputFiles({ name: 'photo.png', mimeType: 'image/png', buffer: png });
  await expect(page.getByTestId('pg-ref-init-item-0')).toHaveText('photo.png');

  // The same picture on another model, whose schema is slow to come.
  const come = await hold(page, /^\/v1\/models\/mock(%2F|\/)base64-refs-image$/);
  await choose('mock/base64-refs-image');
  await expect(generate, 'the picture would be left out').toBeDisabled();
  come();
  await expect(generate).toBeEnabled();
  const run = page.waitForRequest(r => r.method() === 'POST' && new URL(r.url()).pathname === '/v1/images/generations');
  await generate.click();
  expect((await run).postDataJSON()).toMatchObject({ model: 'mock/base64-refs-image', reference_images: [{ type: 'upload', role: 'init' }] });
  await expect(generate).toHaveText('Generate');

  const mend = await failing(page, /^\/v1\/models\/mock(%2F|\/)multipart-refs-image$/);
  await choose('mock/multipart-refs-image');
  await expect(page.getByTestId('playground-schema-error')).toContainText('the database is away');
  await expect(generate).toBeDisabled();
  mend();
  await page.getByTestId('playground-schema-error-retry').click();
  await expect(generate).toBeEnabled();
});

test('the last runs carry their date, newest first, and open from the keyboard', async ({ page }) => {
  await newOwner(page, 'History Co');
  await page.goto('/playground');
  for (const prompt of ['the first idea', 'the second idea']) {
    await page.getByTestId('playground-prompt').fill(prompt);
    await page.getByTestId('playground-generate').click();
    await expect(page.getByTestId('playground-history-row-0')).toContainText(prompt);
  }
  const older = page.getByTestId('playground-history-row-1');
  await expect(older).toContainText('the first idea');
  await expect(older).toContainText('just now');
  await expect(older.locator('time'), 'and when that was').toHaveAttribute('title', new RegExp(String(new Date().getFullYear())));
  await older.getByRole('button', { name: 'the first idea' }).focus();
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('playground-prompt')).toHaveValue('the first idea');

  // Every field is found by its label.
  for (const label of ['Model', 'Prompt', 'Negative prompt', 'Seed', 'Size']) await expect(page.getByLabel(label, { exact: false }).first(), label).toBeVisible();
});

test('the Playground starts with a model that runs, and offers no test model that can’t', async ({ page }) => {
  await newOwner(page, 'No Tests Co');
  // As on every gateway in production: the test provider is off, and one vendor has a key.
  await listing(page, m => m.provider === 'openai');
  await page.goto('/playground');
  const model = page.getByTestId('playground-model');
  await expect(model).toHaveValue(/^openai\//);
  await expect(page.getByTestId('playground-generate')).toBeEnabled();
  await model.click();
  const offered = page.getByTestId('playground-model-options');
  await expect(offered.getByRole('option')).not.toHaveCount(0);
  await expect(offered.getByRole('option').filter({ hasNotText: 'openai/' })).toHaveCount(0);
  await model.fill('mock');
  await expect(offered).toContainText('No model matches');
  // Nor does Compare offer one.
  await page.getByTestId('pg-mode-compare').click();
  await page.getByTestId('pg-model-filter').fill('mock');
  await expect(page.getByTestId('pg-model-picker')).toContainText('No model matches');
});

test('where no model can be used yet the Playground says so, and what to do about it', async ({ page, browser }) => {
  const owner = await newOwner(page, 'No Key Co');
  await listing(page, () => false);
  await page.goto('/playground');
  const none = page.getByTestId('playground-none');
  await expect(none).toContainText('No model can be used yet');
  await expect(page.getByTestId('playground-model')).toHaveValue('');
  await expect(page.getByTestId('playground-generate')).toBeDisabled();
  await none.getByRole('link', { name: 'Add a provider’s key' }).click();
  await expect(page).toHaveURL(/\/providers/);

  const member = await newMember(browser, owner, 'member');
  await listing(member.page, () => false);
  await member.page.goto('/playground');
  await expect(member.page.getByTestId('playground-none')).toContainText('An owner or admin');
  await expect(member.page.getByTestId('playground-none').getByRole('link')).toHaveCount(0);
  await member.close();
});

test('a link chooses the model, and one without a key says so at once, with the way to one', async ({ page, browser }) => {
  const owner = await newOwner(page, 'Link Co');
  const { data } = await owner.call<{ data: Listed[] }>('GET', '/v1/models?provider=openai&media_type=image');
  const lacking = data[0].id;
  await page.goto(`/playground?model=${encodeURIComponent(lacking)}`);
  await expect(page.getByTestId('playground-model')).toHaveValue(lacking);
  const needs = page.getByTestId('playground-model-needs');
  await expect(needs).toContainText('no openai key');
  await expect(needs.getByRole('link')).toHaveAttribute('href', '/providers?open=openai');

  // What is chosen is in the address, so a reload keeps it.
  await chooseModel(page, 'mock/image-gen');
  await expect(needs).toHaveCount(0);
  await page.reload();
  await expect(page.getByTestId('playground-model')).toHaveValue('mock/image-gen');

  const member = await newMember(browser, owner, 'member');
  await member.page.goto(`/playground?model=${encodeURIComponent(lacking)}`);
  await expect(member.page.getByTestId('playground-model-needs')).toContainText('An owner or admin');
  await expect(member.page.getByTestId('playground-model-needs').getByRole('link')).toHaveCount(0);
  await member.close();
});

test('with a provider set up the Playground opens on one of its models, the one the code to copy asks for', async ({ page }) => {
  await newOwner(page, 'Real Pictures Co');
  await listing(page, m => m.provider === 'openai' || m.provider === 'mock');
  await page.goto('/playground');
  await expect(page.getByTestId('playground-model')).toHaveValue('openai/gpt-image-2.6-flare');
  await page.goto('/connect');
  await expect(page.getByTestId('sample-code')).toContainText('openai/gpt-image-2.6-flare');
});

test('the model is found by what is typed, from the keyboard alone', async ({ page }) => {
  await newOwner(page, 'Keyboard Co');
  await page.goto('/playground');
  const model = page.getByTestId('playground-model');
  await expect(model).toHaveValue('mock/visual-image-gen');
  await model.focus();
  await page.keyboard.type('3d mesh-3d');
  const options = page.getByTestId('playground-model-options').getByRole('option');
  await expect(options.first()).toContainText('mock/mesh-3d');
  await page.keyboard.press('Enter');
  await expect(model).toHaveValue('mock/mesh-3d');
  await expect(options, 'picked: the list is gone').toHaveCount(0);
  await expect(model).toBeFocused();

  // The arrows open it where it stands, and Escape leaves what was chosen.
  await page.keyboard.press('ArrowDown');
  const at = () => model.getAttribute('aria-activedescendant').then(id => page.locator(`[id="${id}"]`));
  await expect(await at()).toContainText('mock/mesh-3d');
  await page.keyboard.press('ArrowDown');
  await expect(await at()).not.toContainText('mock/mesh-3d');
  await page.keyboard.press('Escape');
  await expect(options).toHaveCount(0);
  await expect(model).toHaveValue('mock/mesh-3d');

  // Those that lack a key wait behind a button, but for whoever looks for one.
  await model.click();
  await expect(options.filter({ hasText: 'fal/' })).toHaveCount(0);
  await page.keyboard.press('Tab');
  await expect(page.getByTestId('playground-model-more')).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(options.filter({ hasText: 'fal/' }).first()).toBeAttached();
  await model.fill('trellis');
  await expect(options.first()).toContainText('trellis');
  await page.locator('.page-title').click();
  await expect(options, 'pressed somewhere else: the list is gone').toHaveCount(0);
  await expect(model).toHaveValue('mock/mesh-3d');
});

test('a run that takes its time shows that it goes on', async ({ page }) => {
  await newOwner(page, 'Patient Co');
  const answer = await hold(page, /^\/v1\/images\/generations$/, 'POST');
  await page.goto('/playground');
  await page.getByTestId('playground-prompt').fill('a snail');
  await page.getByTestId('playground-generate').click();
  const waiting = page.locator('.stage');
  await expect(waiting).toContainText('Generating…');
  await expect(waiting, 'for whom an image comes at once nothing counts').not.toContainText(' s');
  await expect(waiting).toContainText(/Generating… · [3-9] s/);
  answer();
  await expect(page.getByTestId('playground-image')).toBeVisible();
  await expect(waiting).not.toContainText('generating');

  // On each tile of a comparison too.
  await page.getByTestId('pg-mode-compare').click();
  await page.getByTestId('pg-model-filter').fill('held-video');
  await page.getByTestId('pg-model-mock/held-video').locator('input').check();
  await page.getByTestId('pg-generate').click();
  await expect(page.getByTestId('pg-tile-mock/held-video')).toContainText(/Generating… \d+% · [3-9] s/);
  await page.getByTestId('pg-cancel').click();
  await expect(page.getByTestId('pg-tile-mock/held-video')).toContainText('cancelled');
});

test('a run that got no answer may be made and billed all the same: it says so, and where to look before another', async ({ page }) => {
  await newOwner(page, 'Cut Off Co');
  await page.route(u => u.pathname === '/v1/images/generations', route => route.abort('connectionreset'));
  await page.goto('/playground');
  await page.getByTestId('playground-prompt').fill('a snail');
  await page.getByTestId('playground-generate').click();
  await expect(page.getByTestId('playground-error')).toHaveText(/may be made, and billed, all the same: look under Generations or Logs/);
  await page.getByTestId('pg-mode-compare').click();
  await page.getByTestId('pg-model-mock/image-gen').locator('input').check();
  await page.getByTestId('pg-generate').click();
  await expect(page.getByTestId('pg-tile-error-mock/image-gen')).toContainText('may be made, and billed, all the same');
});

test('nothing moves while a run begins: a double click makes one run, which goes on, and one press on Cancel stops it', async ({ page }) => {
  await newOwner(page, 'Still Page Co');
  const [generate, cancel, stage] = [page.getByTestId('playground-generate'), page.getByTestId('playground-cancel'), page.locator('.stage')];
  await page.goto('/playground');
  // It takes a picture, whose field stands over the button; and why the run before failed is on the page.
  await chooseModel(page, 'mock/base64-refs-image');
  await page.getByTestId('playground-prompt').fill('a cup job_ms=1 job_fails');
  await generate.click();
  await expect(page.getByTestId('playground-error')).toBeVisible();
  await page.getByTestId('playground-prompt').fill('a cup');
  await expect(page.getByTestId('playground-cost')).toBeVisible();

  const posts = sent(page, ['POST'], /^\/v1\/(images|videos)\/generations$/);
  const answer = await hold(page, /^\/v1\/images\/generations$/, 'POST');
  await generate.scrollIntoViewIfNeeded();
  const stood = (await generate.boundingBox())!;
  await doubleClick(page, generate);
  await expect(stage).toContainText('Generating…');
  expect(await generate.boundingBox(), 'the button stays where it was').toEqual(stood);
  expect((await cancel.boundingBox())!.y, 'and Cancel comes below it').toBeGreaterThanOrEqual(stood.y + stood.height);
  answer();
  await expect(page.getByTestId('playground-image')).toBeVisible();
  expect(posts, 'one run').toHaveLength(1);

  // A job, which Cancel would stop on the server.
  await chooseModel(page, 'mock/held-video');
  await expect(page.getByTestId('playground-cost')).toBeVisible();
  const patches = sent(page, ['PATCH'], /^\/v1\/generations\//);
  await generate.scrollIntoViewIfNeeded();
  await press(page, generate);
  // At once: a second after the first half it would be a press of its own.
  await press(page, cancel, 2);
  await expect(stage).toContainText('50%');
  await page.waitForTimeout(300);
  expect(patches, 'the second half of a double click cancels nothing').toEqual([]);
  await press(page, cancel);
  await expect(stage).toContainText('cancelled');
  expect(patches).toHaveLength(1);
});

test('nor does anything move while a comparison begins, with its quote on the page or before it', async ({ page }) => {
  await newOwner(page, 'Still Grid Co');
  const [generate, cancel, tile] = [page.getByTestId('pg-generate'), page.getByTestId('pg-cancel'), page.getByTestId('pg-tile-mock/held-video')];
  await page.goto('/playground');
  await page.getByTestId('pg-mode-compare').click();
  await page.getByTestId('pg-model-filter').fill('held-video');
  await page.getByTestId('pg-model-mock/held-video').locator('input').check();
  await page.getByTestId('pg-prompt').fill('a boat');
  const patches = sent(page, ['PATCH'], /^\/v1\/generations\//);
  const twice = async () => {
    await generate.scrollIntoViewIfNeeded();
    const stood = (await generate.boundingBox())!;
    await doubleClick(page, generate);
    await expect(tile).toContainText('50%');
    expect(await generate.boundingBox()).toEqual(stood);
    expect((await cancel.boundingBox())!.y).toBeGreaterThanOrEqual(stood.y + stood.height);
    expect(patches).toEqual([]);
    await press(page, cancel);
    await expect(tile).toContainText('cancelled');
    await expect(generate).toBeEnabled();
    expect(patches.splice(0)).toHaveLength(1);
  };
  await expect(page.getByTestId('pg-cost')).toHaveText('Estimated cost: $0.25');
  await twice();
  // The quote is on its way: it doesn't come in under the pointer either.
  await hold(page, /^\/v1\/videos\/cost$/, 'POST');
  await page.getByTestId('pg-prompt').fill('a tide');
  await expect(page.getByTestId('pg-cost')).toHaveCount(0);
  await twice();
});

test('a comparison is there again after one of it was taken on in Single mode, by the way back and by its tab', async ({ page }) => {
  await newOwner(page, 'Comes Back Co');
  await page.goto('/playground');
  await page.getByTestId('pg-mode-compare').click();
  for (const model of ['mock/visual-image-gen', 'mock/image-gen']) await page.getByTestId(`pg-model-${model}`).locator('input').check();
  await page.getByTestId('pg-prompt').fill('a boat');
  await page.getByTestId('pg-seed').fill('7');
  await page.getByTestId('pg-generate').click();
  const there = async () => {
    for (const model of ['mock/visual-image-gen', 'mock/image-gen']) await expect(page.getByTestId(`pg-tile-img-${model}`)).toBeVisible();
    await expect(page.getByTestId('pg-selected-count')).toContainText('2');
    await expect(page.getByTestId('pg-seed')).toHaveValue('7');
  };
  await there();
  const posts = sent(page, ['POST'], /^\/v1\/images\/generations$/);
  const goOn = async () => {
    await page.getByTestId('pg-tile-open-mock/image-gen').click();
    await page.getByTestId('large-result-go-on').click();
    await expect(page.getByTestId('playground-model')).toHaveValue('mock/image-gen');
    await expect(page.getByTestId('playground-prompt')).toHaveValue('a boat');
  };
  await goOn();
  await page.goBack();
  await there();
  await goOn();
  await page.getByTestId('pg-mode-compare').click();
  await there();
  // As it stands in the address, a reload shows Compare too, with nothing made yet.
  await page.reload();
  await expect(page.getByTestId('pg-grid-empty')).toBeVisible();
  expect(posts, 'and nothing was made again for it').toEqual([]);
});

test('a comparison under way goes on while Single mode is shown: it is asked about, not sent again, and can be cancelled later', async ({ page }) => {
  await newOwner(page, 'Goes On Beside Co');
  await page.goto('/playground');
  await page.getByTestId('pg-mode-compare').click();
  await page.getByTestId('pg-model-mock/image-gen').locator('input').check();
  await page.getByTestId('pg-model-filter').fill('held-video');
  await page.getByTestId('pg-model-mock/held-video').locator('input').check();
  await page.getByTestId('pg-prompt').fill('a boat');
  const posts = sent(page, ['POST'], /^\/v1\/(images|videos)\/generations$/);
  await page.getByTestId('pg-generate').click();
  await expect(page.getByTestId('pg-tile-img-mock/image-gen')).toBeVisible();
  await expect(page.getByTestId('pg-tile-mock/held-video')).toContainText('50%');
  await page.getByTestId('pg-tile-open-mock/image-gen').click();
  await page.getByTestId('large-result-go-on').click();
  await expect(page.getByTestId('playground-model')).toHaveValue('mock/image-gen');
  const asked = sent(page, ['GET'], /^\/v1\/videos\//);
  await expect.poll(() => asked.length, { timeout: 15_000 }).toBeGreaterThan(1);
  await page.getByTestId('pg-mode-compare').click();
  await expect(page.getByTestId('pg-tile-mock/held-video')).toContainText('50%');
  const patched = page.waitForResponse(r => r.request().method() === 'PATCH' && /\/v1\/generations\//.test(r.url()));
  await page.getByTestId('pg-cancel').click();
  expect((await patched).ok()).toBe(true);
  await expect(page.getByTestId('pg-tile-mock/held-video')).toContainText('cancelled');
  expect(posts, 'each was sent once').toHaveLength(2);

  // A file still on its way is not left as one that never arrives.
  await page.getByTestId('pg-model-mock/held-video').locator('input').uncheck();
  await page.getByTestId('pg-model-filter').fill('base64-refs-image');
  await page.getByTestId('pg-model-mock/base64-refs-image').locator('input').check();
  await page.route(u => u.pathname.startsWith('/v1/uploads/'), async route => { await new Promise(r => setTimeout(r, 1500)); await route.continue().catch(() => {}); });
  await page.getByTestId('pg-ref-init-file').setInputFiles({ name: 'photo.png', mimeType: 'image/png', buffer: png });
  await expect(page.getByTestId('pg-ref-init-item-0')).toContainText('sending');
  await page.getByTestId('pg-mode-single').click();
  await page.getByTestId('pg-mode-compare').click();
  await expect(page.getByTestId('pg-ref-init-item-0')).toHaveText('photo.png');
  await expect(page.getByTestId('pg-generate')).toBeEnabled();
});

test('on a phone what was made comes into view once it is there, and moves nobody who is writing', async ({ browser }) => {
  const context = await browser.newContext({ baseURL: DASHBOARD, viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true });
  const page = await context.newPage();
  await newOwner(page, 'Pocket Pictures Co');
  await page.goto('/playground');
  await page.getByTestId('playground-prompt').fill('a lighthouse');
  await expect(page.getByTestId('playground-cost')).toBeVisible();
  const [generate, image] = [page.getByTestId('playground-generate'), page.getByTestId('playground-image')];
  await generate.tap();
  await expect(image).toBeInViewport({ ratio: 0.95 });
  expect((await page.getByTestId('playground-tab-image').boundingBox())!.y, 'not behind the page’s own head').toBeGreaterThanOrEqual((await page.locator('.sidebar').boundingBox())!.height);

  // Whoever writes the next prompt meanwhile stays where they write.
  const answer = await hold(page, /^\/v1\/images\/generations$/, 'POST');
  await generate.scrollIntoViewIfNeeded();
  await generate.tap();
  await page.getByTestId('playground-prompt').tap();
  await page.keyboard.type(' at dusk');
  const at = await page.evaluate(() => window.scrollY);
  answer();
  await expect(generate).toHaveText('Generate');
  await page.waitForTimeout(300);
  expect(await page.evaluate(() => window.scrollY)).toBe(at);

  // A comparison's results, once all of them are there; and why a run failed.
  await page.getByTestId('pg-mode-compare').tap();
  for (const model of ['mock/visual-image-gen', 'mock/image-gen']) await page.getByTestId(`pg-model-${model}`).locator('input').check();
  await page.getByTestId('pg-generate').tap();
  await expect(page.getByTestId('pg-tile-img-mock/visual-image-gen')).toBeInViewport({ ratio: 0.5 });
  await page.getByTestId('pg-mode-single').tap();
  await page.getByTestId('playground-prompt').fill('a cup job_ms=1 job_fails');
  await generate.scrollIntoViewIfNeeded();
  await generate.tap();
  await expect(page.getByTestId('playground-error')).toBeInViewport({ ratio: 1 });
  await context.close();
});
