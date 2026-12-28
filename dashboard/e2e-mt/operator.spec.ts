import { test, expect } from '@playwright/test';
import { DASHBOARD, MASTER_KEY, answers, asks, failing, newOwner, rand, refuse, sent, vendorsSay, withApiKey } from './support';

// The gateway's operator, signed in with the master key on a hosted gateway
// (playwright.multitenant.config.ts). What they change is the whole gateway's,
// so these run one after the other in this one file.

const auth = { authorization: `Bearer ${MASTER_KEY}` };
const stored = (page: import('@playwright/test').Page) => page.evaluate(() => Object.keys(localStorage).sort());

test('an API key is checked before it is kept, and the master key signs in from /login', async ({ page }) => {
  await page.goto('/login');
  await page.getByTestId('login-use-key').click();
  await page.getByTestId('login-key').fill('any text at all');
  await page.getByTestId('login-key-submit').click();
  await expect(page.getByTestId('login-key-error')).toBeVisible();
  expect(await stored(page)).not.toContain('litegen_api_key');

  await page.getByTestId('login-key').fill(MASTER_KEY);
  await page.getByTestId('login-key-submit').click();
  await expect(page, "a hosted gateway's operator lands on what is spent there").toHaveURL(/\/spend$/);
  await expect(page.getByTestId('auth-status')).toContainText('master key');

  // No change asks for a CSRF token: only a session needs one.
  const csrf = sent(page, ['GET'], /\/v1\/auth\/csrf$/);
  await page.locator('.nav-list').getByRole('link', { name: 'Gateway', exact: true }).click();
  await page.getByTestId('gateway-tab-settings').click();
  const saved = page.waitForResponse(r => r.request().method() === 'PUT' && new URL(r.url()).pathname === '/v1/admin/settings');
  await page.getByTestId('gateway-settings-save').click();
  expect((await saved).status()).toBe(200);
  expect(csrf).toEqual([]);

  await page.getByTestId('key-signout').click();
  await expect(page).toHaveURL(/\/login/);
  expect(await stored(page)).not.toContain('litegen_api_key');
});

test("a hosted gateway's master key is offered only the pages it can use, and none of them is refused", async ({ browser }) => {
  const page = await withApiKey(browser, MASTER_KEY);
  const refused: string[] = [];
  page.on('response', r => { if (r.status() >= 400) refused.push(`${r.request().method()} ${new URL(r.url()).pathname} ${r.status()}`); });
  const answered = answers(page);
  const pages = ['Models', 'Logs', 'Spend', 'Health', 'Audit', 'Gateway'];
  await page.goto('/');
  await expect(page).toHaveURL(/\/spend$/);
  await expect(page.locator('.nav-list a')).toHaveText(pages);
  for (const name of pages) {
    await page.locator('.nav-list').getByRole('link', { name, exact: true }).click();
    await expect(page.locator('.page-title')).toBeVisible();
    await answered();
    await expect(page.locator('.notice-bad'), name).toHaveCount(0);
  }
  await page.goto('/keys');
  await expect(page.getByTestId('needs-org')).toContainText('organization');
  expect(refused).toEqual([]);
  await page.context().close();
});

test('settings that could not be read cannot be saved over', async ({ browser }) => {
  const page = await withApiKey(browser, MASTER_KEY);
  const puts = sent(page, ['PUT'], /^\/v1\/admin\/settings$/);
  await page.goto('/gateway');
  await expect(page.getByTestId('gateway-tab-settings')).toBeVisible();
  const mend = await failing(page, /^\/v1\/admin\/settings$/);
  await page.getByTestId('gateway-tab-settings').click();
  await expect(page.getByTestId('gateway-settings-error')).toContainText('the database is away');
  await expect(page.getByTestId('gateway-settings-save'), 'no form without its data').toHaveCount(0);
  mend();
  await page.getByTestId('gateway-settings-error-retry').click();
  await expect(page.getByTestId('gateway-settings-save')).toBeVisible();
  expect(puts).toEqual([]);
  await page.context().close();
});

test('what the operator lets an organization use holds whatever its Owner sets, and its Owner sees it', async ({ page, browser }) => {
  const owner = await newOwner(page, `Held ${rand()}`);
  const operator = await withApiKey(browser, MASTER_KEY);
  // $5 an image, on the gateway's own key.
  const generate = async () => {
    const { csrf_token } = await owner.call<{ csrf_token: string }>('GET', '/v1/auth/csrf');
    const made = await page.request.post(`${DASHBOARD}/v1/images/generations`, { headers: { 'x-csrf-token': csrf_token }, data: { model: 'mock/expensive-image', prompt: 'a lighthouse' } });
    return { status: made.status(), error: ((await made.json()) as { error?: { code: string; message: string } }).error };
  };
  try {
    await operator.goto('/gateway?tab=organizations');
    const listed = operator.getByTestId(`gateway-org-${owner.org}`);
    await expect(listed).toContainText('no limit');
    await operator.getByTestId(`gateway-org-edit-${owner.org}`).click();
    await operator.getByTestId('org-cap-max').fill('6');
    await operator.getByTestId('org-cap-rpm').fill('600');
    await operator.getByTestId('org-cap-save').click();
    await expect(operator.getByTestId('org-cap-state')).toHaveText('limits set');
    await operator.getByTestId('gateway-org-close').click();
    await expect(listed).toContainText('$6.00');

    await owner.call('PUT', `/v1/orgs/${owner.org}/limits`, { max_budget_usd: 1000 });
    expect((await generate()).status).toBe(200);
    const refused = await generate();
    expect([refused.status, refused.error?.code]).toEqual([402, 'budget_exceeded']);

    await page.goto('/budgets');
    const card = page.getByTestId('org-cap');
    await expect(card).toContainText('only they can change it');
    await expect(page.getByTestId('org-cap-meter')).toContainText('$5.00 of $6.00');
    await expect(page.getByTestId('org-cap-rest')).toHaveText('600 requests a minute');
    await expect(page.getByTestId('limits-row-org_cap')).toContainText('set by its operator');
    await expect(card.getByRole('button')).toHaveCount(0);

    // Taken away, the gateway's default holds from then on, if it has one. It is read, never guessed: a form over limits
    // nobody could read would save an empty budget over it.
    const cap = `/v1/admin/orgs/${owner.org}/limits`;
    await operator.getByTestId(`gateway-org-edit-${owner.org}`).click();
    await expect(operator.getByTestId('org-cap-state')).toHaveText('limits set');
    const back = await failing(operator, new RegExp(`^${cap}$`));
    await asks(operator, operator.getByTestId('org-cap-remove'), [], 'DELETE', new RegExp(`^${cap}$`));
    await expect(operator.getByTestId('org-cap-error')).toContainText('the database is away');
    await expect(operator.getByTestId('org-cap-save')).toHaveCount(0);
    back();
    await operator.getByTestId('org-cap-error-retry').click();
    await expect(operator.getByTestId('org-cap-state')).toHaveText('no limits');
    expect((await generate()).status).toBe(200);

    // The same with a default. (Set for real, it would hold every test's organization meanwhile.)
    await operator.getByTestId('org-cap-rpm').fill('600');
    await operator.getByTestId('org-cap-save').click();
    await expect(operator.getByTestId('org-cap-state')).toHaveText('limits set');
    const row = await (await operator.request.get(`${DASHBOARD}${cap}`, { headers: auth })).json();
    await operator.route(u => u.pathname === cap, route => (route.request().method() === 'GET'
      ? route.fulfill({ status: 200, contentType: 'application/json', body: JSON.stringify({ ...row, rpm_limit: null, max_budget_usd: 3, follows_default: true }) })
      : route.continue()));
    await asks(operator, operator.getByTestId('org-cap-remove'), ['default'], 'DELETE', new RegExp(`^${cap}$`));
    await expect(operator.getByTestId('org-cap-state')).toHaveText('the default');
    await expect(operator.getByTestId('org-cap-max')).toHaveValue('3');
    await expect(operator.getByTestId('org-cap-remove')).toHaveCount(0);
  } finally {
    await operator.context().close();
  }
});

test('the people of a suspended organization are told so, and why, on every page', async ({ page }) => {
  const owner = await newOwner(page, `Late payer ${rand()}`);
  await page.goto('/models');
  await expect(page.getByRole('heading', { name: 'Models', exact: true })).toBeVisible();
  await expect(page.getByTestId('org-suspended')).toHaveCount(0);
  const stop = await page.request.post(`${DASHBOARD}/v1/admin/orgs/${owner.org}/suspend`, { headers: auth, data: { reason: 'The invoice of November is open' } });
  expect(stop.ok(), await stop.text()).toBe(true);
  for (const path of ['/', '/keys']) {
    await page.goto(path);
    await expect(page.getByTestId('org-suspended'), path).toContainText('The invoice of November is open');
  }
  const resumed = await page.request.post(`${DASHBOARD}/v1/admin/orgs/${owner.org}/resume`, { headers: auth });
  expect(resumed.ok(), await resumed.text()).toBe(true);
  await page.reload();
  await expect(page.locator('.page-title').first()).toBeVisible();
  await expect(page.getByTestId('org-suspended')).toHaveCount(0);
});

test('what a vendor said of a key goes with the key, once an import has put another in its place', async ({ browser }) => {
  const page = await withApiKey(browser, MASTER_KEY);
  const verdicts: Parameters<typeof vendorsSay>[1] = { luma: ['refused', 'Luma refused the key'] };
  await vendorsSay(page, verdicts);
  const status = page.getByTestId('gateway-provider-status-luma');
  try {
    await page.goto('/gateway?tab=providers&open=luma');
    await page.getByTestId('gateway-provider-key').fill('luma-mistyped-1111');
    await page.getByTestId('gateway-provider-save').click();
    await expect(status).toHaveText('key refused');

    verdicts.luma = ['accepted', 'Luma accepted the key'];
    await page.getByTestId('gateway-import-open').click();
    // Asking the vendors about made-up keys would leave this machine.
    await page.getByTestId('gateway-import-check').uncheck();
    await page.getByTestId('gateway-import-overwrite').check();
    await page.getByTestId('gateway-import-preview').click();
    await page.getByTestId('gateway-import-run').click();
    await expect(page.getByTestId('gateway-import-row-luma')).toContainText('replaced the stored key');
    await expect(status).toHaveText('key accepted');
    await expect(page.getByTestId('gateway-provider-form'), 'the address asked for it once').toHaveCount(0);
  } finally {
    for (const name of ['luma', 'recraft']) await page.request.delete(`/v1/admin/providers/${name}`, { headers: auth });
    await page.context().close();
  }
});

test('and when its provider is reset: there is no key left that was refused', async ({ browser }) => {
  const page = await withApiKey(browser, MASTER_KEY);
  await vendorsSay(page, { kling: ['refused', 'Kling refused the key (HTTP 401): Auth failed'] });
  try {
    const stored = await page.request.put('/v1/admin/providers/kling', { headers: auth, data: { api_key: 'kling-mistyped-2222' } });
    expect(stored.ok(), await stored.text()).toBe(true);
    await page.goto('/gateway?tab=providers');
    const row = page.getByTestId('gateway-provider-kling');
    await expect(row).toContainText('Kling refused the key (HTTP 401)');
    await asks(page, page.getByTestId('gateway-provider-reset-kling'), ['kling'], 'DELETE', /^\/v1\/admin\/providers\/kling$/);
    await expect(page.getByTestId('gateway-provider-status-kling')).toHaveText('no key');
    await expect(row).not.toContainText('refused');
  } finally {
    await page.request.delete('/v1/admin/providers/kling', { headers: auth });
    await page.context().close();
  }
});

test('provider keys are previewed, then imported, from a file on the server', async ({ browser }) => {
  const page = await withApiKey(browser, MASTER_KEY);
  const configured = async () => ((await (await page.request.get('/v1/admin/providers', { headers: auth })).json()) as { data: Array<{ name: string; source: string; key_hint?: string }> })
    .data.filter(p => p.source === 'runtime').map(p => p.name);
  await vendorsSay(page);
  try {
    await page.goto('/gateway');
    await page.getByTestId('gateway-tab-providers').click();
    await page.getByTestId('gateway-import-open').click();
    // Asking the vendors about made-up keys would leave this machine.
    await page.getByTestId('gateway-import-check').uncheck();
    await page.getByTestId('gateway-import-preview').click();
    await expect(page.getByTestId('gateway-import-result')).toContainText('Nothing is stored yet');
    await expect(page.getByTestId('gateway-import-row-luma')).toContainText('LUMA');
    await expect(page.getByTestId('gateway-import-row-recraft')).toBeVisible();
    expect(await configured(), 'a preview stores nothing').toEqual([]);
    await expect(page.locator('body')).not.toContainText('e2e-luma-key-4242');

    await page.getByTestId('gateway-import-run').click();
    await expect(page.getByTestId('gateway-import-row-luma')).toContainText('imported');
    await expect.poll(async () => (await configured()).sort()).toEqual(['luma', 'recraft']);
    await expect(page.getByTestId('gateway-provider-hint-luma')).toContainText('4242');

    // A file the operator did not list is refused, in the server's words.
    await page.getByTestId('gateway-import-file').fill('/etc/hosts');
    const refused = page.waitForResponse(r => new URL(r.url()).pathname === '/v1/admin/providers/import-keys');
    await page.getByTestId('gateway-import-preview').click();
    const { error } = (await (await refused).json()) as { error: { message: string } };
    await expect(page.getByTestId('gateway-import-error')).toContainText(error.message);
  } finally {
    for (const name of ['luma', 'recraft']) await page.request.delete(`/v1/admin/providers/${name}`, { headers: auth });
    await page.context().close();
  }
});

test('the gateway’s own keys show what their vendors say of them, and what is not set up is no failure', async ({ browser }) => {
  const page = await withApiKey(browser, MASTER_KEY);
  const verdicts: Parameters<typeof vendorsSay>[1] = { mock: ['accepted', 'mock needs no key'] };
  const asked = await vendorsSay(page, verdicts);
  const status = (name: string) => page.getByTestId(`gateway-provider-status-${name}`);
  try {
    await page.goto('/gateway?tab=providers&open=kling');
    // The address names the provider whose key is to be stored.
    await expect(page.getByTestId('gateway-provider-form')).toContainText('kling');
    verdicts.kling = ['refused', 'Kling refused the key (HTTP 401): Auth failed'];
    await page.getByTestId('gateway-provider-key').fill('kling-mistyped-1111');
    await page.getByTestId('gateway-provider-save').click();
    await expect(status('kling')).toHaveText('key refused');
    await expect(page.getByTestId('gateway-provider-kling')).toContainText('Kling refused the key (HTTP 401): Auth failed');
    expect(asked).toContain('/v1/admin/providers/kling/check');

    verdicts.kling = ['accepted', 'Kling accepted the key'];
    await page.getByTestId('gateway-provider-check-kling').click();
    await expect(status('kling')).toHaveText('key accepted');
    // The one the page asks as it opens, for all of them.
    verdicts.kling = ['no credit', 'Kling accepted the key, but the account has no credit'];
    await page.goto('/gateway?tab=providers');
    await expect(status('kling')).toHaveText('no credit');
    await expect(status('kling')).toHaveClass(/unhealthy/);
    verdicts.kling = ['unknown', 'Kling answered HTTP 503'];
    await page.goto('/gateway?tab=providers');
    await expect(status('kling')).toHaveText('not checked');
    await expect(page.getByTestId('gateway-provider-kling')).toContainText('Kling answered HTTP 503');

    await expect(status('vidu')).toHaveText('no key');
    await expect(page.getByTestId('gateway-provider-check-vidu'), 'there is nothing to check').toHaveCount(0);
    await expect(page.locator('[data-testid^="gateway-provider-status-"].unhealthy'), 'nothing here failed').toHaveCount(0);
    await expect(page.getByTestId('gateway-provider-edit-mock'), 'the test models have no key to configure').toHaveCount(0);

    // Asking takes a while, and can fail: the table doesn't wait for it, and says so. (Held back here and not with `hold`, which would let the server ask.)
    let answer = () => {};
    const asking = new Promise<void>(resolve => { answer = resolve; });
    await page.route(u => u.pathname === '/health', async route => { await asking; await route.fallback(); });
    await page.reload();
    await expect(status('kling')).toHaveText('asking…');
    answer();
    await expect(status('kling')).toHaveText('not checked');
    await failing(page, /^\/health$/);
    await page.reload();
    await expect(page.getByTestId('gateway-health-error')).toContainText('the database is away');
    await expect(status('kling'), 'as far as litegen knows itself').toHaveText('active');
  } finally {
    await page.request.delete('/v1/admin/providers/kling', { headers: auth });
    await page.context().close();
  }
});

test('an empty list of routes offers an example, which the gateway takes as it is', async ({ browser }) => {
  const page = await withApiKey(browser, MASTER_KEY);
  try {
    await page.goto('/gateway?tab=routes');
    const text = page.getByTestId('gateway-routes-json');
    await expect(text).toHaveValue('[]');
    await expect(page.getByRole('link', { name: /every field/i })).toHaveAttribute('href', /gateway-settings\.md#model-routes$/);
    await page.getByTestId('gateway-routes-example').click();
    await expect(text).toHaveValue(/"deployments"/);
    await expect(page.getByTestId('gateway-routes-example'), 'it would write over what is there').toHaveCount(0);
    await page.getByTestId('gateway-routes-save').click();
    await expect(page.getByTestId('gateway-routes-source')).toHaveText('runtime');
    await expect(page.getByTestId('gateway-routes-error')).toHaveCount(0);
  } finally {
    await page.request.delete('/v1/admin/routes', { headers: auth });
    await page.context().close();
  }
});

test('a runtime model is edited in place', async ({ browser }) => {
  const page = await withApiKey(browser, MASTER_KEY);
  const id = `mock/editable-${Date.now().toString(36)}`;
  const schema = { id, provider: 'mock', media_type: 'image', display_name: 'Before', description: 'x', pricing: { base_cost_usd: 0.01 }, capabilities: { text_to_image: true }, prompt: { required: true, max_length: 100 } };
  expect((await page.request.post('/v1/admin/models', { headers: auth, data: schema })).ok()).toBe(true);
  try {
    await page.goto('/gateway');
    await page.getByTestId('gateway-model-filter').fill(id);
    await page.getByTestId(`gateway-model-edit-${id}`).click();
    const json = page.getByTestId('gateway-model-json');
    await expect(json).toHaveValue(/Before/);
    await json.fill((await json.inputValue()).replace('0.01', '0.25'));
    await page.getByTestId('gateway-model-save').click();
    await expect(page.getByTestId(`gateway-model-${id}`)).toContainText('$0.25');
  } finally {
    await page.request.delete(`/v1/admin/models/${encodeURIComponent(id)}`, { headers: auth });
    await page.context().close();
  }
});

test("the operator's irreversible actions ask first", async ({ browser }) => {
  const page = await withApiKey(browser, MASTER_KEY);
  const id = `mock/doomed-${rand()}`;
  const created = await page.request.post('/v1/admin/models', {
    headers: auth,
    data: { id, provider: 'mock', media_type: 'image', display_name: 'Doomed', description: 'x', pricing: { base_cost_usd: 0.01 }, capabilities: { text_to_image: true }, prompt: { required: true, max_length: 100 } },
  });
  expect(created.ok(), await created.text()).toBe(true);
  await page.request.put('/v1/admin/providers/openai', { headers: auth, data: { region: 'e2e' } });
  await vendorsSay(page);
  await page.goto('/gateway');
  await page.getByTestId('gateway-model-filter').fill(id);
  await asks(page, page.getByTestId(`gateway-model-delete-${id}`), [id], 'DELETE', /^\/v1\/admin\/models\//);
  await page.getByTestId('gateway-tab-providers').click();
  await asks(page, page.getByTestId('gateway-provider-reset-openai'), ['openai'], 'DELETE', /^\/v1\/admin\/providers\/openai$/);
  await page.getByTestId('gateway-tab-settings').click();
  await asks(page, page.getByTestId('gateway-revoke-links'), ['every'], 'POST', /^\/v1\/admin\/revoke-links$/);
  await page.context().close();
});

test('what is refused far down one of the gateway’s pages is brought into view', async ({ browser }) => {
  const page = await withApiKey(browser, MASTER_KEY);
  await refuse(page, /^\/v1\/admin\/models\//, 'PATCH');
  await refuse(page, /^\/v1\/admin\/revoke-links$/, 'POST');
  await page.goto('/gateway');
  await page.locator('[data-testid^="gateway-model-toggle-"]').last().click();
  await expect(page.getByTestId('gateway-model-change-error')).toBeInViewport({ ratio: 1 });
  await page.getByTestId('gateway-tab-settings').click();
  await page.getByTestId('gateway-revoke-links').click();
  await page.getByTestId('confirm-ok').click();
  await expect(page.getByTestId('gateway-settings-error')).toBeInViewport({ ratio: 1 });
  await page.context().close();
});

test('the audit log names the master key when it acted', async ({ browser }) => {
  const page = await withApiKey(browser, MASTER_KEY);
  await page.request.put('/v1/admin/providers/openai', { headers: auth, data: { region: 'e2e-audit' } });
  await page.goto('/audit');
  await page.locator('[data-testid^="audit-row-"]').filter({ hasText: 'provider.configure' }).first().click();
  await expect(page.locator('[data-testid^="audit-detail-"]').first()).toContainText('the master key');
  await page.request.delete('/v1/admin/providers/openai', { headers: auth });
  await page.context().close();
});
