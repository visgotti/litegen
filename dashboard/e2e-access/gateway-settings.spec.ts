import { test, expect, type APIRequestContext, type Page } from '@playwright/test';
import { createServer } from 'node:http';
import type { AddressInfo } from 'node:net';
import { feature } from '../e2e/support';

// The cache, retries, the vendor timeout and the circuit breaker set on the
// Gateway page (docs/gateway-settings.md), against a real hosted backend
// (playwright.access.config.ts).

const BACKEND = 'http://127.0.0.1:5399';
const MASTER_KEY = 'access-e2e-master';
const PW = 'Password123!';
const RUN = Date.now().toString(36);

/** An org owner's API key. */
async function ownerKey(page: Page): Promise<string> {
  await page.goto('/signup');
  await page.getByTestId('signup-org-name').fill('Cache Co');
  await page.getByTestId('signup-email').fill(`cache-${RUN}@cache.example`);
  await page.getByTestId('signup-password').fill(PW);
  await page.getByTestId('signup-confirm-password').fill(PW);
  await page.getByTestId('signup-submit').click();
  await expect(page.getByTestId('org-switcher')).toBeVisible({ timeout: 15_000 });
  await page.goto('/keys');
  await page.getByTestId('new-key-name').fill('cache-key');
  await page.getByTestId('new-key-scopes').fill('generate,read');
  await page.getByTestId('create-key-btn').click();
  return (await page.getByTestId('key-secret').textContent())!.trim();
}

/** An image answer's `X-Litegen-Cache`. */
async function cacheSays(request: APIRequestContext, key: string, prompt: string, model = 'mock/image-gen'): Promise<string> {
  const r = await request.post(`${BACKEND}/v1/images/generations`, {
    headers: { authorization: `Bearer ${key}` },
    data: { model, prompt },
  });
  expect(r.status(), await r.text()).toBe(200);
  return r.headers()['x-litegen-cache'];
}

/** An image answer's id: a hit's is the earlier generation's. */
async function answerId(request: APIRequestContext, key: string, prompt: string, model: string): Promise<string> {
  const r = await request.post(`${BACKEND}/v1/images/generations`, {
    headers: { authorization: `Bearer ${key}` },
    data: { model, prompt },
  });
  expect(r.status(), await r.text()).toBe(200);
  return ((await r.json()) as { id: string }).id;
}

test('the cache, retries, timeout and breaker, set on the Gateway page', async ({ page, request, browser }) => {
  await feature('An org with a key, to fill the cache with');
  const key = await ownerKey(page);
  expect(await cacheSays(request, key, `a fox ${RUN}`)).toBe('bypass');

  await feature('The gateway admin turns the cache on and tunes retries, the timeout and the breaker');
  const admin = await browser.newContext({ baseURL: 'http://127.0.0.1:5374/' });
  const adminPage = await admin.newPage();
  await adminPage.addInitScript(k => localStorage.setItem('litegen_api_key', k), MASTER_KEY);
  await adminPage.goto('/gateway');
  await adminPage.getByTestId('gateway-tab-settings').click();
  await expect(adminPage.getByTestId('gateway-cache-effective')).toContainText('off');
  await expect(adminPage.getByTestId('gateway-retry-effective')).toContainText('2 retries');
  await expect(adminPage.getByTestId('gateway-breaker-effective')).toContainText('after 5 failures');

  await feature('A setting the API set survives a save from the page (registry NEW 5)');
  const auth = { authorization: `Bearer ${MASTER_KEY}` };
  const before = await (await request.get(`${BACKEND}/v1/admin/settings`, { headers: auth })).json();
  const put = await request.put(`${BACKEND}/v1/admin/settings`, { headers: auth, data: { ...before.settings, cache_max_bytes: 2_097_152 } });
  expect(put.status(), await put.text()).toBe(200);
  await adminPage.reload();
  await adminPage.getByTestId('gateway-tab-settings').click();
  await expect(adminPage.getByTestId('gateway-cache-max-bytes')).toHaveValue('2097152');
  let saved = adminPage.waitForResponse(r => r.request().method() === 'PUT' && new URL(r.url()).pathname === '/v1/admin/settings');
  await adminPage.getByTestId('gateway-settings-save').click();
  expect((await saved).status()).toBe(200);
  const after = await (await request.get(`${BACKEND}/v1/admin/settings`, { headers: auth })).json();
  expect(after.settings.cache_max_bytes, 'the save sent it back').toBe(2_097_152);
  expect(after.effective_cache.max_bytes).toBe(2_097_152);
  await expect(adminPage.getByTestId('gateway-cache-effective')).toContainText('in 2 MiB');

  // Every range is the server's, read from the settings it serves (`limits`):
  // a value outside one never leaves the page.
  const ranges = before.limits as Record<string, { min: number; max: number }>;
  const isPut = (r: { method(): string; url(): string }) => r.method() === 'PUT' && new URL(r.url()).pathname === '/v1/admin/settings';
  let puts = 0;
  adminPage.on('request', r => { if (isPut(r)) puts += 1; });
  await adminPage.getByTestId('gateway-cache-max-bytes').fill('1024');
  await adminPage.getByTestId('gateway-settings-save').click();
  await expect(adminPage.getByTestId('gateway-settings-error'))
    .toContainText(`from ${ranges.cache_max_bytes.min} to ${ranges.cache_max_bytes.max}`);
  await adminPage.getByTestId('gateway-cache-max-bytes').fill('2097152');
  await adminPage.getByTestId('gateway-retries').fill('9');
  await adminPage.getByTestId('gateway-settings-save').click();
  await expect(adminPage.getByTestId('gateway-settings-error'))
    .toContainText(`Retries must be a whole number from ${ranges.retry_max_retries.min} to ${ranges.retry_max_retries.max}`);
  expect(puts, 'nothing was sent').toBe(0);

  // Not a copy: served narrower, the page holds to the narrower range.
  const narrowed = async (route: import('@playwright/test').Route) => {
    if (route.request().method() !== 'GET') return route.continue();
    const response = await route.fetch();
    const body = (await response.json()) as { limits: Record<string, { min: number; max: number }> };
    body.limits.retry_max_retries = { min: 0, max: 3 };
    return route.fulfill({ response, json: body });
  };
  await adminPage.route('**/v1/admin/settings', narrowed);
  await adminPage.reload();
  await adminPage.getByTestId('gateway-tab-settings').click();
  await adminPage.getByTestId('gateway-retries').fill('4');
  await adminPage.getByTestId('gateway-settings-save').click();
  await expect(adminPage.getByTestId('gateway-settings-error')).toContainText('Retries must be a whole number from 0 to 3');
  expect(puts, 'nothing was sent').toBe(0);
  await adminPage.unroute('**/v1/admin/settings', narrowed);
  await adminPage.reload();
  await adminPage.getByTestId('gateway-tab-settings').click();

  // A rule between two settings is the server's to say, in its words.
  await adminPage.getByTestId('gateway-backoff').fill('2000');
  await adminPage.getByTestId('gateway-max-backoff').fill('1000');
  saved = adminPage.waitForResponse(r => isPut(r.request()));
  await adminPage.getByTestId('gateway-settings-save').click();
  const refused = await saved;
  expect(refused.status()).toBe(400);
  const said = ((await refused.json()) as { error: { message: string } }).error.message;
  expect(said).toContain('retry_max_backoff_ms');
  await expect(adminPage.getByTestId('gateway-settings-error')).toContainText(said);
  await adminPage.getByTestId('gateway-max-backoff').fill('');

  await adminPage.getByTestId('gateway-cache-enabled').selectOption('on');
  await adminPage.getByTestId('gateway-cache-ttl').fill('600');
  await adminPage.getByTestId('gateway-cache-size').fill('50');
  await adminPage.getByTestId('gateway-retries').fill('1');
  await adminPage.getByTestId('gateway-backoff').fill('200');
  await adminPage.getByTestId('gateway-vendor-timeout').fill('30');
  await adminPage.getByTestId('gateway-breaker-threshold').fill('3');
  await adminPage.getByTestId('gateway-settings-save').click();
  await expect(adminPage.getByTestId('gateway-settings-error')).toHaveCount(0);
  await expect(adminPage.getByTestId('gateway-cache-effective')).toContainText('on · answers kept 10 min · up to 50');
  await expect(adminPage.getByTestId('gateway-retry-effective')).toContainText('1 retry · waits up to 200 ms');
  await expect(adminPage.getByTestId('gateway-retry-effective')).toContainText('a call to a provider ends after 30 s');
  await expect(adminPage.getByTestId('gateway-breaker-effective')).toContainText('after 3 failures');
  const settings = await (await request.get(`${BACKEND}/v1/admin/settings`, { headers: { authorization: `Bearer ${MASTER_KEY}` } })).json();
  expect(settings.effective_cache).toEqual({ enabled: true, ttl_seconds: 600, max_items: 50, max_bytes: 2_097_152, charge_hits: true });
  expect(settings.effective_retries).toEqual({ max_retries: 1, backoff_ms: 200, max_backoff_ms: 10000 });
  expect(settings.effective_vendor_timeout_seconds).toBe(30);
  expect(settings.effective_circuit_breaker).toEqual({ threshold: 3, open_for_seconds: 30 });

  await feature('The cache answers the repeat, and Clear empties it');
  expect(await cacheSays(request, key, `a fox ${RUN}`)).toBe('miss');
  expect(await cacheSays(request, key, `a fox ${RUN}`)).toBe('hit');

  await feature('A cache hit is marked in the logs, charged its price until Charge cache hits is off');
  const priced = 'mock/expensive-image';
  expect(await cacheSays(request, key, `a priced fox ${RUN}`, priced)).toBe('miss');
  const servedFrom = await answerId(request, key, `a priced fox ${RUN}`, priced);
  await page.goto('/logs');
  const hitRow = page.locator('tr[data-testid^="logs-row-"]').filter({ hasText: priced }).filter({ has: page.locator('[data-testid^="logs-cache-hit-"]') });
  await expect(hitRow).toContainText('$5.00', { timeout: 10_000 });
  // The hit's trace names the generation it was served; the log keeps no copy of the image.
  await hitRow.click();
  await expect(page.getByTestId('trace-visual-from-cache')).toHaveText(`Served from the cache: generation ${servedFrom}`);
  await expect(page.getByTestId('trace-visual-image')).toHaveCount(0);
  await page.getByTestId('trace-panel-close').click();
  await page.goto('/spend');
  await expect(page.locator('[data-testid^="spend-log-cache-hit-"]').first()).toBeVisible({ timeout: 10_000 });
  await adminPage.reload();
  await adminPage.getByTestId('gateway-tab-settings').click();
  await expect(adminPage.getByTestId('gateway-cache-effective')).toContainText('hits charged');
  await adminPage.getByTestId('gateway-cache-charge-hits').selectOption('off');
  saved = adminPage.waitForResponse(r => isPut(r.request()));
  await adminPage.getByTestId('gateway-settings-save').click();
  const freeHits = await saved;
  expect(freeHits.status(), await freeHits.text()).toBe(200);
  expect(freeHits.request().postDataJSON().cache_charge_hits).toBe(false);
  await expect(adminPage.getByTestId('gateway-cache-effective')).toContainText('hits free');
  expect(await cacheSays(request, key, `a priced fox ${RUN}`, priced)).toBe('hit');
  const logged = (await (await request.get(`${BACKEND}/v1/logs?per_page=20`, { headers: { authorization: `Bearer ${key}` } })).json()) as {
    data: Array<{ id: string; model: string; cache_hit?: boolean; cost_usd: number }>;
  };
  const freeHit = logged.data.find(l => l.model === priced && l.cache_hit && l.cost_usd === 0)?.id;
  expect(freeHit, 'a free hit, still marked').toBeTruthy();
  await adminPage.getByTestId('gateway-cache-charge-hits').selectOption('');
  saved = adminPage.waitForResponse(r => isPut(r.request()));
  await adminPage.getByTestId('gateway-settings-save').click();
  expect((await saved).status()).toBe(200);
  await expect(adminPage.getByTestId('gateway-cache-effective')).toContainText('hits charged');

  await feature("A hit's trace deletes the generation it was served: never served again, and the hits' log entries go");
  await page.goto('/logs');
  await page.getByTestId(`logs-row-${freeHit}`).click();
  await expect(page.getByTestId('trace-visual-from-cache')).toHaveText(`Served from the cache: generation ${servedFrom}`);
  await page.getByTestId('trace-delete-files').click();
  await expect(page.getByTestId('confirm-dialog')).toContainText(`from generation ${servedFrom}`);
  await page.getByTestId('confirm-ok').click();
  await expect(page.getByText('Files and request deleted')).toBeVisible();
  await page.getByTestId('trace-panel-close').click();
  const hitEntry = await request.get(`${BACKEND}/v1/logs/${freeHit}/artifact`, { headers: { authorization: `Bearer ${key}` } });
  expect(hitEntry.status(), "the hit's log entry went with its generation").toBe(404);
  expect(await cacheSays(request, key, `a priced fox ${RUN}`, priced)).toBe('miss');
  await adminPage.reload();
  await adminPage.getByTestId('gateway-tab-settings').click();
  await expect(adminPage.getByTestId('gateway-cache-effective')).not.toContainText(' 0 cached now');
  await adminPage.getByTestId('gateway-cache-clear').click();
  await expect(adminPage.getByTestId('gateway-cache-effective')).toContainText(' 0 cached now');
  expect(await cacheSays(request, key, `a fox ${RUN}`)).toBe('miss');

  await feature('Provider credentials sealed at rest, switched on and back off on the page');
  // This backend has a secrets key, so the server takes the setting.
  const seal = adminPage.getByTestId('gateway-encrypt-credentials');
  await expect(seal).toHaveValue('');
  await seal.selectOption('on');
  saved = adminPage.waitForResponse(r => isPut(r.request()));
  await adminPage.getByTestId('gateway-settings-save').click();
  const sealed = await saved;
  expect(sealed.status(), await sealed.text()).toBe(200);
  expect(sealed.request().postDataJSON().encrypt_provider_credentials).toBe(true);
  expect((await (await request.get(`${BACKEND}/v1/admin/settings`, { headers: auth })).json()).settings.encrypt_provider_credentials).toBe(true);
  await adminPage.reload();
  await adminPage.getByTestId('gateway-tab-settings').click();
  await expect(seal).toHaveValue('on');
  await seal.selectOption('');
  saved = adminPage.waitForResponse(r => isPut(r.request()));
  await adminPage.getByTestId('gateway-settings-save').click();
  expect((await saved).status()).toBe(200);
  expect((await (await request.get(`${BACKEND}/v1/admin/settings`, { headers: auth })).json()).settings.encrypt_provider_credentials ?? null).toBeNull();

  // Back to the config's values, as the next spec on this backend expects.
  for (const id of ['gateway-cache-ttl', 'gateway-cache-size', 'gateway-cache-max-bytes', 'gateway-retries', 'gateway-backoff', 'gateway-vendor-timeout', 'gateway-breaker-threshold']) {
    await adminPage.getByTestId(id).fill('');
  }
  await adminPage.getByTestId('gateway-cache-enabled').selectOption('');
  await adminPage.getByTestId('gateway-settings-save').click();
  await expect(adminPage.getByTestId('gateway-cache-effective')).toContainText('off');
  await expect(adminPage.getByTestId('gateway-cache-effective')).toContainText('in 256 MiB');
  await admin.close();
});

test('an alert can be tried where its address is set, and the page says what the receiver answered', async ({ browser }) => {
  await feature('A test alert, sent from the Gateway page to a receiver of this test');
  const got: string[] = [];
  let answer = 204;
  const receiver = createServer((req, res) => {
    let body = '';
    req.on('data', chunk => { body += chunk; }).on('end', () => {
      got.push((JSON.parse(body) as { type: string }).type);
      res.writeHead(answer).end();
    });
  });
  await new Promise<void>(resolve => { receiver.listen(0, '127.0.0.1', resolve); });
  const admin = await browser.newContext({ baseURL: 'http://127.0.0.1:5374/' });
  try {
    const page = await admin.newPage();
    await page.addInitScript(k => localStorage.setItem('litegen_api_key', k), MASTER_KEY);
    await page.goto('/gateway?tab=settings');
    const [address, button, said] = [page.getByTestId('gateway-webhook'), page.getByTestId('gateway-alert-test'), page.getByTestId('gateway-alert-test-result')];
    const save = async () => {
      const saved = page.waitForResponse(r => r.request().method() === 'PUT' && new URL(r.url()).pathname === '/v1/admin/settings');
      await page.getByTestId('gateway-settings-save').click();
      expect((await saved).status()).toBe(200);
    };
    await expect(button, 'there is nowhere to send one yet').toBeDisabled();
    await address.fill(`http://127.0.0.1:${(receiver.address() as AddressInfo).port}/alerts`);
    await expect(button, 'nor is there before the address is saved').toBeDisabled();
    await save();
    await button.click();
    await expect(said).toHaveText('Answered 204');
    expect(got).toEqual(['alert.test']);
    answer = 500;
    await button.click();
    await expect(said).toHaveText('Answered 500');
    // As it was, for the next spec on this backend.
    await address.fill('');
    await save();
  } finally {
    await admin.close();
    await new Promise(resolve => { receiver.close(resolve); });
  }
});

test('a soft alert says that nobody is told while no address is set, and leads to where one is', async ({ browser, request }) => {
  const headers = { authorization: `Bearer ${MASTER_KEY}` };
  const [admin, theirs] = await Promise.all([1, 2].map(() => browser.newContext({ baseURL: 'http://127.0.0.1:5374/' })));
  try {
    const signUp = await theirs.request.post('/v1/auth/signup', { data: { email: `alerted-${RUN}@cache.example`, password: PW, org_name: 'Alerted Co' } });
    expect(signUp.ok(), await signUp.text()).toBe(true);
    const page = await admin.newPage();
    await page.addInitScript(k => localStorage.setItem('litegen_api_key', k), MASTER_KEY);
    const field = page.locator('label.field', { has: page.getByTestId('org-cap-soft') });
    const open = async () => {
      await page.goto('/gateway?tab=organizations');
      await page.getByRole('row', { name: /Alerted Co/ }).getByRole('button', { name: /^Limits of/ }).click();
    };
    await open();
    await expect(field).toContainText('none is set, so nobody is told');
    await field.getByRole('link').click();
    await page.getByTestId('gateway-webhook').fill('https://hooks.example.com/alerts');
    const saved = page.waitForResponse(r => r.request().method() === 'PUT' && new URL(r.url()).pathname === '/v1/admin/settings');
    await page.getByTestId('gateway-settings-save').click();
    expect((await saved).status()).toBe(200);
    await open();
    await expect(field.getByRole('link')).toBeVisible();
    await expect(field).toContainText('alert webhook');
    await expect(field).not.toContainText('none is set');
  } finally {
    // As it was, for the next spec on this backend.
    const { settings } = (await (await request.get(`${BACKEND}/v1/admin/settings`, { headers })).json()) as { settings: object };
    expect((await request.put(`${BACKEND}/v1/admin/settings`, { headers, data: { ...settings, alert_webhook_url: null } })).ok()).toBe(true);
    await admin.close();
    await theirs.close();
  }
});

test('a markup is in every price the pages show, and who runs the gateway reads the provider’s own beside it', async ({ browser }) => {
  const context = (key?: string) => browser.newContext({ baseURL: 'http://127.0.0.1:5374/' }).then(async c => {
    if (key) await c.addInitScript(k => localStorage.setItem('litegen_api_key', k), key);
    return c;
  });
  const [admin, theirs] = [await context(MASTER_KEY), await context()];
  const [operator, customer] = [await admin.newPage(), await theirs.newPage()];
  const markup = async (percent: string) => {
    await operator.goto('/gateway?tab=settings');
    await operator.getByTestId('gateway-markup').fill(percent);
    const saved = operator.waitForResponse(r => r.request().method() === 'PUT' && new URL(r.url()).pathname === '/v1/admin/settings');
    await operator.getByTestId('gateway-settings-save').click();
    expect((await saved).status()).toBe(200);
  };
  try {
    await feature('20% on top of what the providers charge');
    await markup('20');
    await feature('A customer reads what is charged: in the list, on a model’s panel, in the Playground, and as its quote says');
    const signUp = await customer.request.post('/v1/auth/signup', { data: { email: `priced-${RUN}@cache.example`, password: PW, org_name: 'Priced Co' } });
    expect(signUp.ok(), await signUp.text()).toBe(true);
    await customer.goto('/models?q=priced-video');
    const clip = customer.getByTestId('model-row-mock/priced-video');
    await expect(clip).toContainText('$0.12 / s');
    await expect(clip).toContainText('$0.60 for 5 s');
    await clip.click();
    await expect(customer.getByTestId('model-detail-price')).toContainText('$0.12 / s · $0.60 for 5 s');
    await expect(customer.getByTestId('model-detail-own-price'), 'what the gateway pays is its own matter').toHaveCount(0);
    await customer.goto('/playground?model=mock/expensive-image');
    await customer.getByTestId('playground-prompt').fill('a kite');
    await expect(customer.getByTestId('playground-cost')).toHaveText('Estimated cost: $6.00');
    await customer.getByTestId('playground-model').click();
    await expect(customer.getByTestId('playground-model-option-mock/expensive-image')).toContainText('$6.00 / request');

    await feature('Whoever runs the gateway reads both');
    await operator.goto('/models?q=priced-video');
    await expect(operator.getByTestId('models-markup')).toContainText('20%');
    await operator.getByTestId('model-row-mock/priced-video').click();
    await expect(operator.getByTestId('model-detail-price')).toContainText('$0.12 / s');
    await expect(operator.getByTestId('model-detail-own-price')).toContainText('$0.10 / s');
    await operator.goto('/gateway?tab=models');
    await operator.getByTestId('gateway-model-filter').fill('mock/expensive-image');
    const row = operator.getByTestId('gateway-model-mock/expensive-image');
    for (const price of ['$6.00', '$5.00']) await expect(row).toContainText(price);
  } finally {
    // As it was, for the next spec on this backend.
    await markup('');
    await operator.goto('/gateway?tab=models');
    await operator.getByTestId('gateway-model-filter').fill('mock/expensive-image');
    await expect(operator.getByTestId('gateway-model-mock/expensive-image')).toContainText('$5.00');
    await expect(operator.getByTestId('gateway-model-mock/expensive-image')).not.toContainText('$6.00');
    await admin.close();
    await theirs.close();
  }
});
