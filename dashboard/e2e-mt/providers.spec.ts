import { test, expect, type APIRequestContext, type Page } from '@playwright/test';
import { DASHBOARD, MASTER_KEY, anotherOrg, hold, newOwner, sent, vendorsSay, type Owner } from './support';

// The Providers page (playwright.multitenant.config.ts): which models an
// organization may use, ticked and then saved together, and its own vendor keys.
// The server says how the pool reads: `all` allows every model, `select` only
// the ones listed, none included.

const POOL = /^\/v1\/orgs\/[^/]+\/allowed-models$/;

test.beforeEach(async ({ page }) => { await vendorsSay(page); });

interface Pool { mode: 'all' | 'select'; models: string[] }
const poolOf = (owner: Owner) => owner.call<Pool>('GET', `/v1/orgs/${owner.org}/allowed-models`);
const model = (page: Page, id: string) => page.getByTestId(`provider-model-enable-${id}`);

/** Whether the org may make an image with `id`: the server's answer. */
async function mayUse(page: Page, id: string): Promise<number> {
  const csrf = ((await (await page.request.get('/v1/auth/csrf')).json()) as { csrf_token: string }).csrf_token;
  return (await page.request.post('/v1/images/generations', { headers: { 'x-csrf-token': csrf }, data: { model: id, prompt: 'a door' } })).status();
}

test('a new organization may use every model, and the page says so; restricting starts from all of them', async ({ page }) => {
  const owner = await newOwner(page, 'Pool Co');
  const saved = sent(page, ['PUT'], POOL);
  await page.goto('/providers');
  await expect(page.getByTestId('pool-mode-all')).toBeChecked();
  await expect(page.getByTestId('pool-summary')).toContainText('Every model');
  await page.getByTestId('provider-toggle-mock').click();
  await expect(page.getByTestId('provider-toggle-mock'), 'not "0 enabled"').toContainText(/all \d+ allowed/);
  await expect(model(page, 'mock/image-gen')).toBeChecked();
  await expect(model(page, 'mock/image-gen'), 'nothing to tick until the org is restricted').toBeDisabled();
  expect(saved, 'opening the page changes nothing').toEqual([]);

  // Restricting takes nothing away by itself: every model stays ticked.
  await page.getByTestId('pool-mode-select').check();
  await expect(model(page, 'mock/image-gen')).toBeEnabled();
  await expect(model(page, 'mock/image-gen')).toBeChecked();

  // Then one model is taken away, and only that one, once it is saved.
  await model(page, 'mock/image-gen').uncheck();
  await expect(page.getByTestId('pool-unsaved')).toContainText('not saved yet');
  expect(saved, 'ticking sends nothing').toEqual([]);
  await page.getByTestId('pool-save').click();
  await expect(page.getByTestId('pool-unsaved')).toHaveCount(0);
  const pool = await poolOf(owner);
  expect(pool.mode).toBe('select');
  expect(pool.models).toContain('mock/visual-image-gen');
  expect(pool.models).not.toContain('mock/image-gen');
  expect(await mayUse(page, 'mock/image-gen')).toBe(403);
  expect(await mayUse(page, 'mock/visual-image-gen')).toBe(200);
});

/** A model of the operator's own, for one test: its id, and what the operator does to it. */
async function shortLived(request: APIRequestContext, name: string) {
  const headers = { authorization: `Bearer ${MASTER_KEY}` };
  const id = `mock/${name}-${Date.now().toString(36)}`;
  const at = `${DASHBOARD}/v1/admin/models`;
  const added = await request.post(at, { headers, data: { id, provider: 'mock', media_type: 'image', display_name: name, description: 'x', pricing: { base_cost_usd: 0.01 }, capabilities: { text_to_image: true }, prompt: { required: true, max_length: 100 } } });
  expect(added.ok(), await added.text()).toBe(true);
  const one = `${at}/${encodeURIComponent(id)}`;
  return {
    id,
    delete: async () => expect((await request.delete(one, { headers })).ok()).toBe(true),
    switchOff: async () => expect((await request.patch(one, { headers, data: { disabled: true } })).ok()).toBe(true),
  };
}

test('a model the operator deletes while the page is open does not stop the rest from being saved', async ({ page, request }) => {
  const [gone, off] = [await shortLived(request, 'gone'), await shortLived(request, 'off')];
  const owner = await newOwner(page, 'Gone Co');
  await owner.call('PUT', `/v1/orgs/${owner.org}/allowed-models`, { mode: 'select', models: ['mock/image-gen', off.id] });
  // Not served just now, and the organization's all the same.
  await off.switchOff();
  await page.goto('/providers');
  await page.getByTestId('provider-toggle-mock').click();
  await model(page, gone.id).check();
  await gone.delete();
  // Another goes while the page looks which are left.
  let refused = 0;
  await page.route(u => POOL.test(u.pathname), route => {
    if (route.request().method() !== 'PUT' || ++refused !== 2) return route.fallback();
    return route.fulfill({ status: 400, json: { error: { type: 'invalid_request_error', code: 'unknown_model', message: "unknown model 'mock/another'" } } });
  });
  await page.getByTestId('pool-save').click();
  await expect(page.getByTestId('pool-unsaved')).toHaveCount(0);
  expect(await poolOf(owner)).toMatchObject({ mode: 'select', models: ['mock/image-gen', off.id] });
  await off.delete();
});

test('no model ticked means no model allowed, and the page says what that does', async ({ page }) => {
  const owner = await newOwner(page, 'None Co');
  await owner.call('PUT', `/v1/orgs/${owner.org}/allowed-models`, { mode: 'select', models: ['mock/image-gen'] });
  await page.goto('/providers');
  await page.getByTestId('provider-toggle-mock').click();
  await model(page, 'mock/image-gen').uncheck();
  await expect(page.getByTestId('pool-none')).toContainText('refused');
  expect(await mayUse(page, 'mock/image-gen'), 'nothing is cut off before it is saved').toBe(200);
  await page.getByTestId('pool-save').click();
  await expect.poll(() => poolOf(owner)).toMatchObject({ mode: 'select', models: [] });
  expect(await mayUse(page, 'mock/image-gen'), 'the server refuses it too').toBe(403);
  await page.getByTestId('pool-mode-all').check();
  await page.getByTestId('pool-save').click();
  await expect.poll(async () => (await poolOf(owner)).mode).toBe('all');
  expect(await mayUse(page, 'mock/image-gen')).toBe(200);
});

test('ticks are saved together, once, on a slow line too; a refused save keeps them', async ({ page }) => {
  const owner = await newOwner(page, 'Quick Co');
  await owner.call('PUT', `/v1/orgs/${owner.org}/allowed-models`, { mode: 'select', models: ['mock/held-video'] });
  let refuse = true;
  await page.route(u => POOL.test(u.pathname), async route => {
    if (route.request().method() !== 'PUT') return route.continue();
    if (refuse) return route.fulfill({ status: 500, json: { error: { message: 'the database is away', type: 'internal_error' } } });
    await new Promise(r => setTimeout(r, 400));
    return route.continue();
  });
  await page.goto('/providers');
  await page.getByTestId('provider-toggle-mock').click();
  await expect(model(page, 'mock/held-video')).toBeChecked();
  const picks = ['mock/image-gen', 'mock/visual-image-gen', 'mock/video-gen'];
  for (const id of picks) await model(page, id).click();
  await page.getByTestId('pool-save').click();
  await expect(page.getByTestId('pool-save-error')).toContainText('the database is away');
  for (const id of picks) await expect(model(page, id), 'still ticked').toBeChecked();

  refuse = false;
  const saved = sent(page, ['PUT'], POOL);
  await page.getByTestId('pool-save').dblclick();
  await expect(page.getByTestId('pool-unsaved')).toHaveCount(0);
  expect(saved, 'pressed twice, saved once').toHaveLength(1);
  expect([...(await poolOf(owner)).models].sort()).toEqual([...picks, 'mock/held-video'].sort());
  for (const id of picks) await expect(model(page, id)).toBeChecked();
});

test('what the gateway lets the organization use is said where its models are ticked', async ({ page }) => {
  const owner = await newOwner(page, 'Held to one');
  const held = (limits: unknown) => page.request.put(`${DASHBOARD}/v1/admin/orgs/${owner.org}/limits`, { headers: { authorization: `Bearer ${MASTER_KEY}` }, data: limits });
  await page.goto('/providers');
  await expect(page.getByTestId('pool-summary')).toContainText('Every model may be used');
  await expect(page.getByTestId('pool-operators')).toHaveCount(0);

  expect((await held({ max_budget_usd: 50, allowed_models: ['mock/image-gen', 'mock/video-gen'] })).status()).toBe(200);
  // Until that is known, nothing is said of how many may be used.
  const go = await hold(page, /^\/v1\/limits$/);
  await page.reload();
  await expect(page.getByTestId('provider-toggle-mock')).toBeVisible();
  await expect(page.getByTestId('pool-mode-all')).toBeVisible();
  await expect(page.getByTestId('pool-summary')).toHaveCount(0);
  go();
  await expect(page.getByTestId('pool-summary')).toContainText(/^2 of \d+ models/);
  await expect(page.getByTestId('pool-operators')).toContainText('only mock/image-gen and mock/video-gen');
  await expect(page.getByTestId('provider-toggle-mock')).toContainText(/\D2\/\d+ allowed/);
  await expect(page.getByTestId('provider-toggle-fal')).toContainText(/\D0\/\d+ allowed/);

  expect((await held({ max_budget_usd: 50, allowed_models: [] })).status()).toBe(200);
  await page.reload();
  await expect(page.getByTestId('pool-operators')).toContainText('no model');
});

test('a list of three among hundreds is a few clicks, and none of them cuts anything off', async ({ page }) => {
  const owner = await newOwner(page, 'Three Co');
  await page.goto('/providers');
  await page.getByTestId('pool-mode-select').check();
  await page.getByTestId('pool-tick-none').click();
  await page.getByTestId('provider-filter').fill('mock/v');
  await model(page, 'mock/visual-image-gen').check();
  await model(page, 'mock/video-gen').check();
  expect(await mayUse(page, 'mock/image-gen'), 'not saved yet').toBe(200);
  await page.getByTestId('pool-discard').click();
  await expect(page.getByTestId('pool-mode-all'), 'as it was').toBeChecked();

  await page.getByTestId('pool-mode-select').check();
  await page.getByTestId('pool-tick-none').click();
  await model(page, 'mock/visual-image-gen').check();
  await page.getByTestId('pool-save').click();
  await expect.poll(() => poolOf(owner)).toMatchObject({ mode: 'select', models: ['mock/visual-image-gen'] });

  // The application chooses among what its organization may use.
  await page.getByTestId('app-models-mode-select').check();
  await expect(page.getByTestId('app-models-none')).toContainText('refused');
  await expect(page.getByTestId('app-model-mock/image-gen')).toHaveCount(0);
  await page.getByTestId('app-model-mock/visual-image-gen').check();
  await page.getByTestId('app-models-save').click();
  await expect.poll(() => owner.call('GET', `/v1/apps/${owner.app}/allowed-models`)).toEqual({ mode: 'select', models: ['mock/visual-image-gen'] });
});

test('what is not saved yet is said, with its Save, wherever the page is scrolled to', async ({ page }) => {
  await newOwner(page, 'Long Page Co');
  await page.goto('/providers');
  await page.getByTestId('pool-mode-select').check();
  const { height, windows } = await page.evaluate(() => ({ height: document.documentElement.scrollHeight, windows: document.documentElement.scrollHeight / innerHeight }));
  expect(windows, 'a page longer than two windows').toBeGreaterThan(2);
  for (const at of [0, height / 2, height]) {
    await page.evaluate(top => window.scrollTo({ top }), at);
    await expect(page.getByTestId('pool-save'), `scrolled to ${Math.round(at)}`).toBeInViewport({ ratio: 1 });
  }
});

test('nothing can be ticked before this organization’s pool has loaded, or when it could not be', async ({ page }) => {
  const owner = await newOwner(page, 'Loaded A');
  await owner.call('PUT', `/v1/orgs/${owner.org}/allowed-models`, { mode: 'select', models: ['mock/image-gen', 'mock/video-gen'] });
  const b = await anotherOrg(owner, 'Loaded B');
  await owner.call('PUT', `/v1/orgs/${b.org}/allowed-models`, { mode: 'select', models: ['mock/mesh-3d'] });
  let failing = true;
  await page.route(u => u.pathname === `/v1/orgs/${b.org}/allowed-models`, route => (
    failing ? route.fulfill({ status: 500, json: { error: { message: 'the pool could not be read', type: 'internal_error' } } }) : route.continue()));
  await page.goto('/providers');
  await expect(page.getByTestId('pool-mode-select')).toBeChecked();
  const saved = sent(page, ['PUT'], POOL);
  await page.getByTestId('org-switcher').selectOption(b.org);
  await expect(page.getByTestId('pool-error')).toContainText('the pool could not be read');
  await page.getByTestId('provider-toggle-mock').click();
  await expect(model(page, 'mock/image-gen'), "neither A's ticks nor an empty list").toHaveCount(0);
  failing = false;
  await page.getByTestId('pool-error-retry').click();
  await expect(model(page, 'mock/mesh-3d')).toBeChecked();
  await expect(model(page, 'mock/image-gen')).not.toBeChecked();
  expect(saved).toEqual([]);
});

test('a key that could not be saved stays typed, and the page says why', async ({ page }) => {
  await newOwner(page, 'Keep Co');
  await page.route(u => /\/provider-credentials$/.test(u.pathname), route => (
    route.request().method() === 'POST'
      ? route.fulfill({ status: 400, json: { error: { message: 'This server has no secrets key, so it stores no credentials', type: 'secrets_not_configured' } } })
      : route.continue()));
  await page.goto('/providers');
  await page.getByTestId('provider-toggle-fal').click();
  await page.getByTestId('provider-key-field-fal-key-0').fill('fal-pasted-key');
  await page.getByTestId('provider-key-save-fal').click();
  await expect(page.getByTestId('provider-key-error-fal')).toContainText('no secrets key');
  await expect(page.getByTestId('provider-key-field-fal-key-0')).toHaveValue('fal-pasted-key');
});

test('a key row missing a field is pointed at, not dropped', async ({ page }) => {
  await newOwner(page, 'Half Co');
  const posts = sent(page, ['POST'], /\/provider-credentials$/);
  await page.goto('/providers');
  await page.getByTestId('provider-toggle-bedrock').click();
  await page.getByTestId('provider-key-field-bedrock-key_id-0').fill('AKIAEXAMPLE');
  await page.getByTestId('provider-key-save-bedrock').click();
  await expect(page.getByTestId('provider-key-error-bedrock')).toBeVisible();
  await expect(page.getByTestId('provider-key-field-bedrock-key_secret-0')).toHaveAttribute('aria-invalid', 'true');
  expect(posts).toEqual([]);
});

test('saving over a stored key says that it replaces it, and asks', async ({ page }) => {
  const owner = await newOwner(page, 'Replace Co');
  await owner.call('POST', `/v1/orgs/${owner.org}/provider-credentials`, { provider: 'fal', credentials: { api_keys: [{ key: 'first-key-1111' }] } });
  const posts = sent(page, ['POST'], /\/provider-credentials$/);
  await page.goto('/providers');
  await expect(page.getByTestId('provider-section-fal')).toContainText('configured');
  await expect(page.getByTestId('provider-key-replaces-fal')).toContainText('replace');
  await page.getByTestId('provider-key-field-fal-key-0').fill('second-key-2222');
  await page.getByTestId('provider-key-save-fal').click();
  await expect(page.getByTestId('confirm-dialog')).toContainText('fal');
  expect(posts, 'nothing is sent before the answer').toEqual([]);
  await page.getByTestId('confirm-ok').click();
  await expect(page.getByTestId('provider-section-fal')).toContainText('2222');
});

test('what stands beside the keys is asked for, shown back, and outlives new keys', async ({ page }) => {
  const owner = await newOwner(page, 'Beside Co');
  await page.goto('/providers');
  await page.getByTestId('provider-toggle-alibaba').click();
  const key = page.getByTestId('provider-key-field-alibaba-key-0');
  const [region, workspace] = ['region', 'workspace_id'].map(f => page.getByTestId(`provider-key-setting-alibaba-${f}`));
  await key.fill('sk-first-1111');
  await region.fill('cn-beijing');
  await workspace.fill('llm-1');
  await page.getByTestId('provider-key-save-alibaba').click();
  await expect(page.getByTestId('provider-section-alibaba')).toContainText('1111');
  await page.reload();
  await expect(region).toHaveValue('cn-beijing');
  await expect(workspace).toHaveValue('llm-1');
  await key.fill('sk-second-2222');
  await workspace.fill('');
  await page.getByTestId('provider-key-save-alibaba').click();
  await page.getByTestId('confirm-ok').click();
  await expect(page.getByTestId('provider-section-alibaba')).toContainText('2222');
  const stored = await owner.call('GET', `/v1/orgs/${owner.org}/provider-credentials`);
  expect(stored).toMatchObject([{ provider: 'alibaba', settings: { region: 'cn-beijing' } }]);
  expect((stored as [{ settings: object }])[0].settings).not.toHaveProperty('workspace_id');
});

test('a model that needs more than the key says what, until it is stored', async ({ page }) => {
  const owner = await newOwner(page, 'Bucket Co');
  const pair = { credential_sets: [{ key_id: 'AKIAEXAMPLE', key_secret: 'not-a-real-secret' }] };
  const store = (credentials: object) => owner.call('POST', `/v1/orgs/${owner.org}/provider-credentials`, { provider: 'bedrock', credentials });
  await store(pair);
  await page.goto('/providers');
  const needs = page.getByTestId('provider-model-needs-bedrock/luma.ray-v2:0');
  await expect(needs).toContainText('Bucket for videos');
  // Looking for the model alone changes nothing of what is said.
  await page.getByTestId('provider-filter').fill('ray-v2');
  await expect(needs).toBeVisible();
  await expect(page.getByTestId('provider-status-bedrock')).toHaveText('configured');
  await page.getByTestId('provider-model-open-bedrock/luma.ray-v2:0').click();
  await expect(page.getByTestId('model-detail-needs')).toContainText('Bucket for videos');
  await page.getByTestId('model-detail-close').click();

  await store({ ...pair, s3_output_uri: 's3://bucket-co/clips' });
  await page.reload();
  await page.getByTestId('provider-filter').fill('ray-v2');
  await expect(page.getByTestId('provider-model-open-bedrock/luma.ray-v2:0')).toBeVisible();
  await expect(needs).toHaveCount(0);
});

test('a stored key is shown to its vendor, and what it says stands beside the key', async ({ page }) => {
  const owner = await newOwner(page, 'Checked Co');
  const verdicts: Parameters<typeof vendorsSay>[1] = { vidu: ['refused', 'Vidu refused the key (HTTP 401): Invalid key'] };
  const asked = await vendorsSay(page, verdicts);
  await page.goto('/providers?open=vidu');
  const [status, verdict, key] = ['provider-status-vidu', 'provider-verdict-vidu', 'provider-key-field-vidu-key-0'].map(id => page.getByTestId(id));
  await expect(key, 'the address opens the provider it names').toBeFocused();
  await expect(page.getByTestId('provider-key-check-vidu'), 'nothing to check yet').toHaveCount(0);
  await key.fill('vidu-mistyped-1111');
  await page.getByTestId('provider-key-save-vidu').click();
  await expect(verdict).toContainText('Vidu refused the key (HTTP 401): Invalid key');
  await expect(verdict, 'where the key was typed, far down the page').toBeInViewport({ ratio: 1 });
  await expect(status).toHaveText('key refused');
  expect(asked).toEqual([`/v1/orgs/${owner.org}/provider-credentials/vidu/check`]);
  expect(await owner.call('GET', `/v1/orgs/${owner.org}/provider-credentials`), 'stored all the same').toMatchObject([{ provider: 'vidu' }]);

  // The form is where it was: the right one goes in its place.
  verdicts.vidu = ['accepted', 'Vidu accepted the key'];
  await key.fill('vidu-right-2222');
  await page.getByTestId('provider-key-save-vidu').click();
  await page.getByTestId('confirm-ok').click();
  await expect(verdict).toContainText('Vidu accepted the key');
  await expect(status).toHaveText('configured');

  // Later: nothing is asked by itself, and one press asks.
  await page.reload();
  await expect(status).toHaveText('configured');
  await expect(verdict).toHaveCount(0);
  expect(asked).toHaveLength(2);
  // A new account at a vendor: a good key, and nothing to pay with.
  verdicts.vidu = ['no credit', 'Vidu accepted the key, but the account has no credit'];
  await page.getByTestId('provider-key-check-vidu').click();
  await expect(verdict).toContainText('until that account is topped up at vidu');
  await expect(status).toHaveText('no credit');
  verdicts.vidu = ['unknown', 'Vidu didn’t answer within 10 s'];
  await page.getByTestId('provider-key-check-vidu').click();
  await expect(verdict).toContainText('didn’t answer');
  await expect(status, 'which says nothing of the key').toHaveText('configured');
  await page.route(u => /\/check$/.test(u.pathname), route => route.fulfill({ status: 429, headers: { 'retry-after': '20' }, json: { error: { message: 'Too many checks', type: 'rate_limit_error', code: 'rate_limit_exceeded' } } }));
  await page.getByTestId('provider-key-check-vidu').click();
  await expect(page.getByTestId('provider-key-error-vidu')).toContainText('Too many checks. Try again in 20 seconds.');
});

test('the test models ask for no key', async ({ page }) => {
  await newOwner(page, 'Tests Co');
  await page.goto('/providers?open=mock');
  await expect(page.getByTestId('provider-tests')).toContainText('no key');
  await expect(page.locator('[data-testid^="provider-key-field-mock"]')).toHaveCount(0);
  await expect(page.getByTestId('provider-tests').getByRole('button'), 'the gateway’s operator turns them on and off').toHaveCount(0);
});

test('"needs key" is only for a provider nobody has set up', async ({ page }) => {
  await newOwner(page, 'Label Co');
  await page.goto('/providers');
  // The gateway runs the mock provider itself; nothing serves fal here.
  await expect(page.getByTestId('provider-status-mock')).toContainText('ready');
  await expect(page.getByTestId('provider-status-fal')).toHaveText('needs key');
});

test('a saved model allowlist can be widened on Budgets', async ({ page }) => {
  const owner = await newOwner(page, 'Widen Co');
  await owner.call('PUT', `/v1/orgs/${owner.org}/limits`, { allowed_models: ['mock/image-gen'] });
  await page.goto('/budgets');
  const editor = page.getByTestId('org-limits');
  await editor.locator('summary').click();
  await expect(page.getByTestId('org-limits-model-mock/image-gen')).toBeChecked();
  await page.getByTestId('org-limits-model-mock/video-gen').check();
  await page.getByTestId('org-limits-save').click();
  await expect.poll(async () => [...(await owner.call<{ allowed_models: string[] }>('GET', `/v1/orgs/${owner.org}/limits`)).allowed_models].sort())
    .toEqual(['mock/image-gen', 'mock/video-gen']);
});
