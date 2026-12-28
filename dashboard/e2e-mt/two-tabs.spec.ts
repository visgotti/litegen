import { test, expect, type Page } from '@playwright/test';
import { MASTER_KEY, asks, hold, newOwner, sent, withApiKey } from './support';

// A form goes to the server whole. Two people may have the same one open, or
// one person in two tabs. A save sends nothing this tab didn't show: what
// somebody else saved meanwhile is shown first, with what was changed here over
// it, and the next save goes through. (`owner.call` is the other tab.)

/** Press `save`: nothing is sent, and `error` says that somebody else saved. */
async function heldBack(page: Page, save: string, error: string, path: string | RegExp) {
  const puts = sent(page, ['PUT'], typeof path === 'string' ? new RegExp(`^${path}$`) : path);
  await page.getByTestId(save).click();
  await expect(page.getByTestId(error)).toContainText('Somebody else saved this meanwhile');
  expect(puts).toEqual([]);
}

test('a save of limits shows what was set meanwhile, and saves over that', async ({ page }) => {
  const owner = await newOwner(page, 'Two tabs');
  const path = `/v1/orgs/${owner.org}/limits`;
  const stored = () => owner.call('GET', path);
  const field = (name: string) => page.getByTestId(`org-limits-${name}`);
  await owner.call('PUT', path, { max_budget_usd: 300, budget_duration: '30d', allowed_models: ['mock/image-gen', 'mock/expensive-image'] });
  await page.goto('/budgets');
  await expect(field('max')).toHaveValue('300');
  await field('max').fill('600');
  await owner.call('PUT', path, { max_budget_usd: 10, budget_duration: '1d', rpm_limit: 9, allowed_models: ['mock/image-gen'] });
  await heldBack(page, 'org-limits-save', 'org-limits-error', path);
  await expect(field('max'), 'what was typed stays').toHaveValue('600');
  await expect(field('duration'), 'and is seen to be a day').toHaveValue('1d');
  await expect(field('rpm')).toHaveValue('9');
  expect(await stored()).toMatchObject({ max_budget_usd: 10 });

  await field('duration').selectOption('30d');
  await field('save').click();
  await expect(field('error')).toHaveCount(0);
  await expect.poll(stored).toMatchObject({ max_budget_usd: 600, budget_duration: '30d', rpm_limit: 9, allowed_models: ['mock/image-gen'] });

  // Limits that somebody removed don't come back unseen.
  await field('rpm').fill('5');
  await owner.call('DELETE', path);
  await heldBack(page, 'org-limits-save', 'org-limits-error', path);
  await expect(field('max')).toHaveValue('');
  await expect(field('state')).toHaveText('no limits');
  await field('save').click();
  await expect(field('state')).toHaveText('limits set');
  expect(await stored()).toMatchObject({ max_budget_usd: null, budget_duration: null, rpm_limit: 5 });
});

test('what is typed while a save is under way stays', async ({ page }) => {
  const owner = await newOwner(page, 'A slow save');
  const path = `/v1/orgs/${owner.org}/limits`;
  await page.goto('/budgets');
  await page.getByTestId('org-limits-max').fill('50');
  const go = await hold(page, new RegExp(`^${path}$`), 'PUT');
  await page.getByTestId('org-limits-save').click();
  await page.getByTestId('org-limits-rpm').fill('60');
  go();
  await expect(page.getByTestId('org-limits-state')).toHaveText('limits set');
  await expect(page.getByTestId('org-limits-rpm')).toHaveValue('60');
  await page.getByTestId('org-limits-save').click();
  await expect.poll(() => owner.call('GET', path)).toMatchObject({ max_budget_usd: 50, rpm_limit: 60 });
});

test('a save whose answer was lost is no one else’s', async ({ page }) => {
  const owner = await newOwner(page, 'A lost answer');
  const path = `/v1/orgs/${owner.org}/limits`;
  await page.goto('/budgets');
  await page.getByTestId('org-limits-max').fill('50');
  // litegen stores it, and a proxy in front of it says that it doesn't answer.
  let lost = true;
  await page.route(u => u.pathname === path, async route => {
    if (route.request().method() !== 'PUT' || !lost) return route.fallback();
    lost = false;
    await route.fetch();
    await route.fulfill({ status: 502, contentType: 'text/html', body: 'Bad gateway' });
  });
  await page.getByTestId('org-limits-save').click();
  await expect(page.getByTestId('org-limits-error')).toBeVisible();
  await page.getByTestId('org-limits-save').click();
  await expect(page.getByTestId('org-limits-state')).toHaveText('limits set');
  await expect(page.getByTestId('org-limits-error')).toHaveCount(0);
});

test('limits of an end user or a key are saved where they were opened, whatever organization is chosen meanwhile', async ({ page }) => {
  const owner = await newOwner(page, 'Here');
  const there = await owner.call<{ id: string }>('POST', '/v1/orgs', { name: 'There' });
  await owner.call('POST', '/v1/end-users', { id: 'cust_1' });
  await owner.call('POST', '/v1/keys', { name: 'k' });
  const pages = [
    ['/end-users', () => page.getByTestId('end-user-limits-cust_1').click(), 'end-user-limits', /^\/v1\/end-users\/cust_1\/limits$/],
    // The form of the only key there is, open by itself.
    ['/budgets', () => expect(page.getByTestId('key-limits')).toContainText('Budget of the API key k'), 'key-limits', /^\/v1\/keys\/[^/]+\/limits$/],
  ] as const;
  for (const [at, open, form, path] of pages) {
    await page.goto(at);
    await page.getByTestId('org-switcher').selectOption(owner.org);
    await open();
    await page.getByTestId(`${form}-max`).fill('500');
    const go = await hold(page, path);
    const put = page.waitForRequest(r => r.method() === 'PUT' && path.test(new URL(r.url()).pathname));
    await page.getByTestId(`${form}-save`).click();
    await page.getByTestId('org-switcher').selectOption(there.id);
    go();
    expect((await (await put).allHeaders())['x-litegen-org-id'], at).toBe(owner.org);
  }
});

test('a text of the gateway takes nothing in while it is saved, since the answer takes its place', async ({ browser }) => {
  const operator = await withApiKey(browser, MASTER_KEY);
  for (const [tab, path, method, text, save] of [
    ['routes', '/v1/admin/routes', 'PUT', 'gateway-routes-json', 'gateway-routes-save'],
    ['models', '/v1/admin/models', 'POST', 'gateway-model-json', 'gateway-model-create'],
  ] as const) {
    let go = () => {};
    const held = new Promise<void>(done => { go = done; });
    await operator.route(u => u.pathname === path, async route => {
      if (route.request().method() !== method) return route.fallback();
      await held;
      await route.fulfill({ status: 400, json: { error: { type: 'validation_error', code: 'invalid', message: 'not now' } } });
    });
    await operator.goto(`/gateway?tab=${tab}`);
    const typed = operator.getByTestId(text);
    await expect(typed).toBeEditable();
    await operator.getByTestId(save).click();
    await expect(typed, tab).not.toBeEditable();
    go();
    await expect(typed, tab).toBeEditable();
  }
  await operator.context().close();
});

test("a save of an application's files shows who may open them by now", async ({ page }) => {
  const owner = await newOwner(page, 'Two tabs, files');
  const path = `/v1/apps/${owner.app}/access`;
  await page.goto('/organization');
  await expect(page.getByTestId('access-mode')).toHaveValue('');
  await page.getByTestId('access-retention').fill('30');
  await owner.call('PUT', path, { mode: 'private' });
  await heldBack(page, 'access-save', 'access-error', path);
  await expect(page.getByTestId('access-mode')).toHaveValue('private');
  await page.getByTestId('access-save').click();
  await expect.poll(async () => (await owner.call<{ overrides: unknown }>('GET', path)).overrides).toMatchObject({ mode: 'private', retention_days: 30 });
});

test('keys typed for one bucket never go to another', async ({ page }) => {
  const owner = await newOwner(page, 'Two tabs, a bucket');
  const path = `/v1/apps/${owner.app}/storage`;
  const bucket = (name: string, key: string) => ({ bucket_name: name, region: 'us-east-1', endpoint_url: 'https://s3.example.com', access_key_id: `AKIA${key}`, secret_access_key: `secret-${key}` });
  await owner.call('PUT', path, bucket('acme-old', '1111'));
  await page.goto('/organization');
  await expect(page.getByTestId('storage-bucket')).toHaveValue('acme-old');
  await page.getByTestId('storage-access-key-id').fill('AKIA2222');
  await page.getByTestId('storage-secret').fill('secret-2222');
  await owner.call('PUT', path, bucket('acme-new', '3333'));
  await heldBack(page, 'storage-save', 'storage-error', path);
  await expect(page.getByTestId('storage-bucket')).toHaveValue('acme-new');
  await expect(page.getByTestId('storage-access-key-id')).toHaveValue('AKIA2222');
  expect(await owner.call('GET', path)).toMatchObject({ bucket_name: 'acme-new', access_key_id_hint: expect.stringContaining('3333') });
});

test('a save of the allowed models shows the ones that were taken away meanwhile', async ({ page }) => {
  const owner = await newOwner(page, 'Two tabs, models');
  const path = `/v1/orgs/${owner.org}/allowed-models`;
  const only = (...models: string[]) => ({ mode: 'select', models });
  const [a, b, c] = ['mock/image-gen', 'mock/expensive-image', 'mock/video-gen'];
  const box = (id: string) => page.getByTestId(`provider-model-enable-${id}`);
  await owner.call('PUT', path, only(a, b, c));
  await page.goto('/providers');
  await page.getByTestId('provider-filter').fill('mock');
  await box(a).uncheck();
  await owner.call('PUT', path, only(a, b));
  await heldBack(page, 'pool-save', 'pool-save-error', path);
  await expect(box(c)).not.toBeChecked();
  await expect(box(a)).not.toBeChecked();
  await page.getByTestId('pool-save').click();
  await expect(page.getByTestId('pool-unsaved')).toHaveCount(0);
  expect(await owner.call('GET', path)).toEqual(only(b));

  // Both take the same one away: it is done, and nothing is left to save.
  await owner.call('PUT', path, only(a, b));
  await page.reload();
  await page.getByTestId('provider-filter').fill('mock');
  await box(a).uncheck();
  await owner.call('PUT', path, only(b));
  await page.getByTestId('pool-save').click();
  await expect(page.getByTestId('pool-unsaved')).toHaveCount(0);
  await expect(page.getByTestId('toast-info')).toContainText('Allowed models saved');
  expect(await owner.call('GET', path)).toEqual(only(b));
});

// Between "every model" and a list there are no ticks to tell apart. The page
// said that theirs was shown, showed this tab's own, and took theirs away with
// the next press.
test('allowed models chosen meanwhile are replaced only when that is said', async ({ page }) => {
  const owner = await newOwner(page, 'Two tabs, one list');
  const only = (...models: string[]) => ({ mode: 'select', models });
  const [a, b] = ['mock/image-gen', 'mock/video-gen'];
  for (const [path, card] of [[`/v1/orgs/${owner.org}/allowed-models`, 'pool'], [`/v1/apps/${owner.app}/allowed-models`, 'app-models']] as const) {
    await page.goto('/providers');
    await page.getByTestId('provider-filter').fill('mock');
    await page.getByTestId(`${card}-mode-select`).check();
    if (card === 'pool') await page.getByTestId('pool-tick-none').click();
    await page.getByTestId(card === 'pool' ? `provider-model-enable-${a}` : `app-model-${a}`).check();
    await owner.call('PUT', path, only(b));
    const puts = sent(page, ['PUT'], new RegExp(`^${path}$`));

    await page.getByTestId(`${card}-save`).click();
    await expect(page.getByTestId('confirm-dialog')).toContainText(`allowed ${b} since this page read the list. Yours allows ${a} instead.`);
    await page.getByTestId('confirm-cancel').click();
    expect(puts, card).toEqual([]);
    await page.getByTestId(`${card}-discard`).click();
    expect(await owner.call('GET', path), card).toEqual(only(b));
    await expect(page.getByTestId(`${card}-mode-select`), 'theirs is shown').toBeChecked();
    await expect(page.getByTestId(card === 'pool' ? `provider-model-enable-${b}` : `app-model-${b}`)).toBeChecked();

    // Agreed to, it is replaced.
    await owner.call('PUT', path, { mode: 'all', models: [] });
    await page.getByTestId(card === 'pool' ? `provider-model-enable-${a}` : `app-model-${a}`).check();
    await page.getByTestId(`${card}-save`).click();
    await expect(page.getByTestId('confirm-dialog')).toContainText('allowed every model');
    await page.getByTestId('confirm-ok').click();
    await expect.poll(() => owner.call('GET', path), card).toEqual(only(a, b));
  }
});

test("the gateway's settings, routes and models are not put back as this tab once read them", async ({ browser, page }) => {
  const operator = await withApiKey(browser, MASTER_KEY);
  const call = async (method: string, path: string, data?: unknown) => {
    const answer = await page.request.fetch(path, { method, data, headers: { authorization: `Bearer ${MASTER_KEY}` } });
    expect(answer.ok(), `${method} ${path}: ${await answer.text()}`).toBe(true);
    return answer.json();
  };
  const [settings, routes] = ['/v1/admin/settings', '/v1/admin/routes'];
  const before = ((await call('GET', settings)) as { settings: Record<string, unknown> }).settings;
  const model = (base_cost_usd: number) => ({ id: 'mock/two-tabs-model', provider: 'mock', media_type: 'image', display_name: 'Two tabs', description: 'Made by a browser test', pricing: { base_cost_usd }, capabilities: { text_to_image: true }, prompt: { required: true, max_length: 500 } });
  // To where the model runs anyway.
  const route = (strategy: string) => ({ model: 'mock/image-gen', strategy, deployments: [{ provider: 'mock' }] });
  try {
    await operator.goto('/gateway?tab=settings');
    // Neither changes what any other test sees.
    await operator.getByTestId('gateway-cache-size').fill('9000');
    await call('PUT', settings, { ...before, storage_access_signed_url_ttl_seconds: 4000 });
    await heldBack(operator, 'gateway-settings-save', 'gateway-settings-error', settings);
    await expect(operator.getByTestId('gateway-access-ttl')).toHaveValue('4000');
    await operator.getByTestId('gateway-settings-save').click();
    await expect(operator.getByTestId('gateway-settings-error')).toHaveCount(0);
    await expect.poll(async () => ((await call('GET', settings)) as { settings: { cache_max_items: number } }).settings.cache_max_items).toBe(9000);
    expect(((await call('GET', settings)) as { settings: unknown }).settings).toMatchObject({ cache_max_items: 9000, storage_access_signed_url_ttl_seconds: 4000 });

    // Routes are one text, so two changes of it can't be told apart: whoever saves over another's is asked.
    await operator.goto('/gateway?tab=routes');
    const typed = operator.getByTestId('gateway-routes-json');
    await expect(typed).toBeVisible();
    await typed.fill(JSON.stringify([route('fallback')]));
    await call('PUT', routes, { routes: [route('lowest_cost')] });
    const puts = sent(operator, ['PUT'], /^\/v1\/admin\/routes$/);
    await asks(operator, operator.getByTestId('gateway-routes-save'), ['meanwhile'], 'PUT', /^\/v1\/admin\/routes$/);
    expect(puts).toHaveLength(1);
    expect(((await call('GET', routes)) as { routes: unknown }).routes).toMatchObject([{ strategy: 'fallback' }]);

    // A model is one text as well, its price in it.
    await call('POST', '/v1/admin/models', model(1));
    await operator.goto('/gateway?tab=models');
    await operator.getByTestId('gateway-model-edit-mock/two-tabs-model').click();
    await operator.getByTestId('gateway-model-json').fill(JSON.stringify({ ...model(1), description: 'mine' }));
    await call('PUT', '/v1/admin/models/mock/two-tabs-model', model(3));
    await asks(operator, operator.getByTestId('gateway-model-save'), ['mock/two-tabs-model', 'meanwhile'], 'PUT', /^\/v1\/admin\/models\/mock/);
  } finally {
    await page.request.delete('/v1/admin/models/mock/two-tabs-model', { headers: { authorization: `Bearer ${MASTER_KEY}` } });
    await call('PUT', settings, before);
    await call('DELETE', routes);
    await operator.context().close();
  }
});
