import { test, expect } from '@playwright/test';
import { BACKEND, DASHBOARD, actsIn, dayText, newMember, newOwner, openKey, sent } from './support';

// API keys, end users and applications (playwright.multitenant.config.ts):
// what a key's status says, and the changes the pages offer.

const works = async (request: import('@playwright/test').APIRequestContext, key: string) => (
  await request.get(`${BACKEND}/v1/models`, { headers: { authorization: `Bearer ${key}` } })).status();

test('pressing Create twice makes one key, whose secret is on screen', async ({ page }) => {
  const owner = await newOwner(page, 'Double Co');
  await page.route(u => u.pathname === '/v1/keys', async route => {
    if (route.request().method() === 'POST') await new Promise(r => setTimeout(r, 500));
    await route.continue();
  });
  await page.goto('/keys');
  const posts = sent(page, ['POST'], /^\/v1\/keys$/);
  await page.getByTestId('new-key-name').fill('once');
  await page.getByTestId('create-key-btn').dblclick();
  await expect(page.getByTestId('key-secret')).toBeVisible();
  await page.waitForTimeout(800);
  expect(posts).toHaveLength(1);
  expect((await owner.call<{ data: unknown[] }>('GET', '/v1/keys')).data).toHaveLength(1);

  await page.goto('/connect');
  const more = sent(page, ['POST'], /^\/v1\/keys$/);
  await page.getByTestId('connect-create-key').dblclick();
  await expect(page.getByTestId('key-secret')).toBeVisible();
  await page.waitForTimeout(800);
  expect(more).toHaveLength(1);
});

test('blocked, expired and revoked are told apart, and a block can be lifted', async ({ page, request }) => {
  const owner = await newOwner(page, 'Status Co');
  const key = await owner.call<{ id: string; key: string }>('POST', '/v1/keys', { name: 'blockable', scopes: 'generate' });
  const over = new Date(Date.now() + 1500);
  const old = await owner.call<{ id: string }>('POST', '/v1/keys', { name: 'lapsed', scopes: 'generate', expires_at: over.toISOString() });
  await expect.poll(() => Date.now() > over.getTime()).toBe(true);
  await page.goto('/keys');
  await expect(page.getByTestId(`key-status-${old.id}`)).toHaveText('expired');
  await openKey(page, old.id);
  await expect(page.getByTestId(`key-expires-${old.id}`)).toContainText(dayText(over));
  await page.getByTestId('key-panel-close').click();
  await openKey(page, key.id);
  await page.getByTestId(`key-block-${key.id}`).click();
  await expect(page.getByTestId(`key-status-${key.id}`)).toHaveText('blocked');
  expect(await works(request, key.key)).toBe(401);
  await page.getByTestId(`key-unblock-${key.id}`).click();
  await expect(page.getByTestId(`key-status-${key.id}`)).toHaveText('active');
  expect(await works(request, key.key)).toBe(200);
  await page.getByTestId(`revoke-key-${key.id}`).click();
  await page.getByTestId('confirm-ok').click();
  await expect(page.getByTestId('key-panel-status')).toHaveText('revoked');
  await expect(page.getByTestId(`key-unblock-${key.id}`), 'a revoked key stays revoked').toHaveCount(0);
});

test('a key can be given an expiry, and have it taken off', async ({ page }) => {
  const owner = await newOwner(page, 'Expiry Co');
  // A day that is always to come: a key can't be made for one that has passed.
  const when = `${new Date().getFullYear() + 1}-03-01T09:30`;
  await page.goto('/keys');
  await page.getByTestId('new-key-name').fill('for a while');
  await page.getByTestId('new-key-expires').fill(when);
  await page.getByTestId('create-key-btn').click();
  await expect(page.getByTestId('key-secret')).toBeVisible();
  const { data: [key] } = await owner.call<{ data: Array<{ id: string; expires_at: string | null }> }>('GET', '/v1/keys');
  expect(Date.parse(key.expires_at!), 'the local time typed').toBe(Date.parse(when));
  await openKey(page, key.id);
  await page.getByTestId(`edit-key-${key.id}`).click();
  await expect(page.getByTestId('edit-expires')).toHaveValue(when);
  await page.getByTestId('edit-expires').fill('');
  await page.getByTestId('save-edit-btn').click();
  await expect(page.getByTestId(`edit-row-${key.id}`)).toHaveCount(0);
  expect((await owner.call<{ data: Array<{ expires_at?: string | null }> }>('GET', '/v1/keys')).data[0].expires_at ?? null).toBeNull();
});

test('keys are found by what is typed, the revoked ones wait behind a switch, and each row says whose it is, when it was used and what it spent', async ({ page, browser, request }) => {
  const owner = await newOwner(page, 'Many Keys Co');
  const member = await newMember(browser, owner, 'member');
  try {
    const make = (name: string, call = owner.call) => call<{ id: string; key: string; public_id: string }>('POST', '/v1/keys', { name, scopes: 'generate' });
    const [ios, batch, old] = [await make('iOS app'), await make('Nightly batch'), await make('Old one')];
    const theirs = await make('a member’s own', member.call);
    await owner.call('DELETE', `/v1/keys/${old.id}`);
    const used = await request.post(`${BACKEND}/v1/images/generations`, { headers: { authorization: `Bearer ${ios.key}` }, data: { model: 'mock/expensive-image', prompt: 'dear' } });
    expect(used.ok()).toBe(true);

    await page.goto('/keys');
    const rows = page.locator('[data-testid^="key-row-"]');
    const row = (id: string) => page.getByTestId(`key-row-${id}`);
    await expect(rows).toHaveCount(3);
    for (const said of [owner.email, '$5.00', /just now|min ago/]) await expect(row(ios.id)).toContainText(said);
    await expect(row(batch.id)).toContainText('never');
    await expect(row(theirs.id)).toContainText(member.email);

    const find = page.getByTestId('keys-find');
    for (const [typed, id] of [['NIGHTLY', batch.id], [ios.public_id.slice(8, 20), ios.id], [member.email, theirs.id]]) {
      await find.fill(typed);
      await expect(rows, typed).toHaveCount(1);
      await expect(row(id)).toBeVisible();
    }
    await find.fill('old one');
    await expect(page.getByTestId('no-keys-msg')).toContainText('1 revoked');
    const [box, words] = [page.getByTestId('keys-revoked'), page.locator('label', { has: page.getByTestId('keys-revoked') })];
    expect((await words.boundingBox())!.height, 'the box stands beside its words').toBeLessThan(2.5 * (await box.boundingBox())!.height);
    await box.check();
    await expect(row(old.id)).toContainText('revoked');
    await find.fill('');
    await expect(rows).toHaveCount(4);

    await page.getByRole('button', { name: 'Spent' }).click();
    await expect(rows.first(), 'the dearest first').toHaveAttribute('data-testid', `key-row-${ios.id}`);
    await page.getByRole('button', { name: 'Name' }).click();
    await expect(rows.first()).toHaveAttribute('data-testid', `key-row-${theirs.id}`);
  } finally {
    await member.close();
  }
});

test('Copy takes the id that the row shows, and a key’s panel leads to its requests, its spend and its budget', async ({ page, context }) => {
  const owner = await newOwner(page, 'Copy Co');
  const key = await owner.call<{ id: string; public_id: string; prefix: string }>('POST', '/v1/keys', { name: 'iOS app', scopes: 'generate', rpm_limit: 60 });
  await context.grantPermissions(['clipboard-read', 'clipboard-write']);
  await page.goto('/keys');
  await page.getByTestId(`key-copy-${key.id}`).click();
  expect(await page.evaluate(() => navigator.clipboard.readText()), 'not the beginning of its secret').toBe(key.public_id);
  await expect(page.getByTestId('key-panel'), 'the press was the button’s').toHaveCount(0);

  // The address of a key: from a request, an audit entry, a colleague. Revoked ones have one too.
  await owner.call('DELETE', `/v1/keys/${key.id}`);
  await page.goto(`/keys?key=${key.id}`);
  const panel = page.getByTestId('key-panel');
  for (const said of ['iOS app', 'revoked', key.public_id, owner.email]) await expect(panel).toContainText(said);
  await expect(page.getByTestId(`key-rpm-${key.id}`)).toHaveText('60');
  for (const [link, to] of [['requests', `/logs?key_id=${key.id}`], ['spend', `/spend?key_id=${key.id}`], ['budget', `/budgets?key=${key.id}`], ['audit', `/audit?target_id=${key.id}`]]) {
    await expect(page.getByTestId(`key-${link}-link`)).toHaveAttribute('href', to);
  }
  await page.goto('/keys?key=00000000-0000-0000-0000-00000000dead');
  await expect(page.getByTestId('key-panel')).toContainText('no such key here');
});

test('an application is renamed, one is made once, and a second organization is made', async ({ page }) => {
  const owner = await newOwner(page, 'Names Co');
  await page.goto('/organization');
  await page.getByTestId(`app-rename-${owner.app}`).click();
  await page.getByTestId('app-rename-name').fill('Storefront');
  await page.getByTestId('app-rename-save').click();
  await expect(page.getByTestId(`app-row-${owner.app}`)).toContainText('Storefront');
  await expect(page.getByTestId('app-switcher')).toContainText('Storefront');

  await page.route(u => /\/apps$/.test(u.pathname), async route => {
    if (route.request().method() === 'POST') await new Promise(r => setTimeout(r, 400));
    await route.continue();
  });
  await page.getByTestId('app-create-name').fill('Only one');
  await page.getByTestId('app-create-submit').dblclick();
  await expect(page.locator('[data-testid^="app-row-"]').filter({ hasText: 'Only one' })).toHaveCount(1);
  await page.waitForTimeout(700);
  expect((await owner.call<Array<{ name: string }>>('GET', `/v1/orgs/${owner.org}/apps`)).filter(a => a.name === 'Only one')).toHaveLength(1);

  await expect(page.getByTestId('org-new-note'), 'the gateway’s keys are for the first').toContainText('provider keys of its own');
  await page.getByTestId('org-new-name').fill('Names Two');
  await page.getByTestId('org-new-create').click();
  await expect(actsIn(page), 'the dashboard acts in the new one').toHaveText('Names Two');
});

test("an end user's alias can be changed", async ({ page }) => {
  const owner = await newOwner(page, 'Alias Co');
  await owner.call('POST', '/v1/end-users', { id: 'cust_7', alias: 'Old name' });
  await page.goto('/end-users');
  await page.getByTestId('end-user-alias-edit-cust_7').click();
  await page.getByTestId('end-user-alias-input').fill('New name');
  await page.getByTestId('end-user-alias-save').click();
  await expect(page.getByTestId('end-user-row-cust_7')).toContainText('New name');
  expect(await owner.call('GET', '/v1/end-users/cust_7')).toMatchObject({ alias: 'New name' });
});

test('each role is offered what the server lets it do, and nothing it refuses', async ({ page, browser }) => {
  const owner = await newOwner(page, 'Offers Co');
  await owner.call('POST', '/v1/end-users', { id: 'cust_1' });
  const video = await owner.call<{ id: string }>('POST', '/v1/videos/generations', { model: 'mock/held-video', prompt: 'x' });
  const admin = await newMember(browser, owner, 'admin');
  const second = await newMember(browser, owner, 'admin');
  const member = await newMember(browser, owner, 'member');
  const viewer = await newMember(browser, owner, 'viewer');
  const none = async (p: import('@playwright/test').Page, ids: string[]) => {
    for (const id of ids) await expect(p.locator(`[data-testid^="${id}"]`), `${id} is not offered`).toHaveCount(0);
  };
  const menu = (p: import('@playwright/test').Page, name: string) => p.locator('.nav-list').getByRole('link', { name, exact: true });
  try {
    for (const { page: p } of [member, viewer]) {
      await p.goto('/end-users');
      await expect(p.getByTestId('end-user-row-cust_1')).toBeVisible();
      await none(p, ['end-user-create', 'end-user-block-', 'end-user-delete-', 'end-user-alias-edit-']);
      for (const name of ['Gateway', 'Audit', 'Providers']) await expect(menu(p, name), `${name} is not in the menu`).toHaveCount(0);
    }
    await viewer.page.goto('/keys');
    await expect(viewer.page.locator('.page-title')).toHaveText('API keys');
    await none(viewer.page, ['create-key-btn', 'edit-key-', 'key-rotate-', 'revoke-key-']);
    await viewer.page.goto('/connect');
    await expect(viewer.page.getByTestId('connect-ai-url')).toBeVisible();
    await none(viewer.page, ['connect-create-key']);

    // An Admin acts on people below them, and invites no equal.
    await admin.page.goto('/members');
    await expect(admin.page.getByTestId(`member-edit-${member.email}`)).toBeVisible();
    await none(admin.page, [`member-edit-${second.email}`, `member-remove-${second.email}`, `member-reset-password-${second.email}`, 'member-transfer-']);
    await admin.page.getByTestId('members-invite-btn').click();
    await expect(admin.page.getByTestId('invite-role').locator('option')).toHaveText(['Member', 'Viewer']);
    await page.goto('/members');
    await page.getByTestId('members-invite-btn').click();
    await expect(page.getByTestId('invite-role').locator('option')).toHaveText(['Admin', 'Member', 'Viewer']);
    await expect(menu(page, 'Gateway'), 'a hosted Owner does not run the gateway').toHaveCount(0);
  } finally {
    await owner.call('PATCH', `/v1/generations/${video.id}`, { status: 'cancelled' });
    for (const p of [admin, second, member, viewer]) await p.close();
  }
});

test('the list says how much of its budget each key has spent, for a while or for good, and asks nothing more for it', async ({ page }) => {
  const owner = await newOwner(page, 'Budget Column Co');
  const make = async (name: string, more: object = {}) => {
    const key = await owner.call<{ id: string; key: string }>('POST', '/v1/keys', { name, scopes: 'generate', ...more });
    const used = await page.request.post(`${BACKEND}/v1/images/generations`, { headers: { authorization: `Bearer ${key.key}` }, data: { model: 'mock/expensive-image', prompt: 'dear' } });
    expect(used.ok(), await used.text()).toBe(true);
    return key.id;
  };
  const monthly = await make('monthly', { limits: { max_budget_usd: 20, budget_duration: '1mo' } });
  const quota = await make('for good', { token_quota: 25 });
  const both = await make('both', { token_quota: 1000, limits: { max_budget_usd: 5, budget_duration: '1d', max_parallel_requests: 2, allowed_models: ['mock/expensive-image'] } });
  const without = await make('without');
  const limits = sent(page, ['GET'], /\/limits$/);
  await page.goto('/keys');
  const spent = (id: string) => page.getByTestId(`key-quota-${id}`);
  await expect(spent(monthly)).toContainText('$5.00 / $20.00');
  await expect(spent(monthly)).toContainText(/resets in \d+ days/);
  await expect(spent(quota)).toHaveText('$5.00 / $25.00');
  await expect(spent(both), 'the one that stops it first').toContainText('$5.00 / $5.00');
  await expect(spent(both)).not.toContainText('$1,000.00');
  await expect(spent(without)).toHaveText('$5.00');
  // Its own panel has both.
  await openKey(page, both);
  for (const said of ['$5.00 of $1,000.00 · Lifetime', /\$5\.00 of \$5\.00 · Daily · resets in/, '2 at once · 1 model']) await expect(page.getByTestId('key-panel')).toContainText(said);
  expect(limits, 'the list brings them').toEqual([]);

  // The Overview counts either among those near their end.
  await page.goto('/');
  const near = page.locator('[data-testid^="overview-quota-row-"]');
  await expect(near).toHaveCount(3);
  await expect(near.first()).toContainText('both');
  await expect(near.first()).toContainText('$5.00 / $5.00');
});

test('a quota says that it is for the key’s whole life, and leads to where so much a month is set', async ({ page }) => {
  const owner = await newOwner(page, 'Whole Life Co');
  const { id } = await owner.call<{ id: string }>('POST', '/v1/keys', { name: 'shop', scopes: 'generate', token_quota: 50 });
  const field = (tid: string) => page.locator('label.field', { has: page.getByTestId(tid) });
  await page.goto('/keys');
  await expect(field('new-key-token-quota')).toContainText('whole life');
  await expect(field('new-key-token-quota').getByRole('link')).toHaveAttribute('href', '/budgets');
  // With a line under it, it still stands in a row with the others.
  const top = async (tid: string) => Math.round((await page.getByTestId(tid).boundingBox())!.y);
  for (const width of [1440, 1360, 1280]) {
    await page.setViewportSize({ width, height: 900 });
    expect(new Set([await top('new-key-name'), await top('new-key-token-quota'), await top('new-key-rpm-limit')]).size, `one line at ${width} px`).toBe(1);
  }

  await openKey(page, id);
  await expect(page.getByTestId('key-panel')).toContainText(/\$0\.00 of \$50\.00 · Lifetime/);
  await page.getByTestId(`edit-key-${id}`).click();
  await field('edit-token-quota').getByRole('link').click();
  await expect(page, 'to this key’s').toHaveURL(new RegExp(`/budgets\\?key=${id}$`));
  await expect(page.getByTestId('key-limits-max')).toBeVisible();
});

test('what somebody else set of a key its person only tightens, and is told so at the field', async ({ page, browser }) => {
  const owner = await newOwner(page, 'Held Co');
  const member = await newMember(browser, owner, 'member');
  try {
    const { id } = await member.call<{ id: string }>('POST', '/v1/keys', { name: 'script', scopes: 'generate' });
    await owner.call('PATCH', `/v1/keys/${id}`, { token_quota: 20, rpm_limit: 30 });
    await owner.call('PUT', `/v1/keys/${id}/limits`, { max_budget_usd: 5, allowed_models: ['mock/image-gen'] });
    const p = member.page;
    const field = (tid: string) => p.locator('label.field', { has: p.getByTestId(tid) });
    await p.goto(`/keys?key=${id}`);
    await p.getByTestId(`edit-key-${id}`).click();
    await p.getByTestId('edit-token-quota').fill('50');
    await p.getByTestId('save-edit-btn').click();
    await expect(field('edit-token-quota')).toContainText(/Somebody else set .*: ask the Owner or an Admin/);
    await expect(p.getByTestId('edit-token-quota')).toHaveAttribute('aria-invalid', 'true');
    await expect(p.getByTestId('edit-error'), 'said once').toHaveCount(0);
    await expect(p.getByTestId('edit-rpm-limit')).not.toHaveAttribute('aria-invalid', 'true');
    const top = async (tid: string) => Math.round((await p.getByTestId(tid).boundingBox())!.y);
    expect([await top('edit-name'), await top('edit-rpm-limit')], 'its neighbours stay in its line').toEqual(Array(2).fill(await top('edit-token-quota')));
    await p.getByTestId('edit-token-quota').fill('10');
    await p.getByTestId('save-edit-btn').click();
    await expect(p.getByTestId(`edit-row-${id}`), 'less is theirs to set').toHaveCount(0);

    // The budget and the models, set under Budgets, alike.
    await p.goto(`/budgets?key=${id}`);
    await p.getByTestId('key-limits-max').fill('9');
    await p.getByTestId('key-limits-save').click();
    await expect(field('key-limits-max')).toContainText('Somebody else set');
    await p.getByTestId('key-limits-max').fill('4');
    await p.getByTestId('key-limits-allowed').click();
    await p.getByTestId('key-limits-only').uncheck();
    await p.getByTestId('key-limits-save').click();
    await expect(p.getByTestId('key-limits-allowed-error')).toContainText('you can take models off the list');
    await expect(p.getByTestId('key-limits-error')).toHaveCount(0);
    // To take all of them off is about no field.
    await p.getByTestId('key-limits-remove').click();
    await p.getByTestId('confirm-ok').click();
    await expect(p.getByTestId('key-limits-error')).toContainText('you can\'t take them off yourself');
  } finally {
    await member.close();
  }
});

test('a press on a column’s head sorts all the keys there are, of which the first fifty show', async ({ page }) => {
  await newOwner(page, 'Hundreds Of Keys Co');
  // As the server lists them, the newest first; the dearest is the oldest.
  const keys = Array.from({ length: 60 }, (_, i) => ({
    id: `00000000-0000-0000-0000-0000000000${String(i).padStart(2, '0')}`, name: `Key ${String(60 - i).padStart(2, '0')}`, prefix: 'sk_live_x', public_id: `pk_${i}`, scopes: 'generate', status: 'active', is_active: true,
    created_at: new Date(Date.UTC(2026, 10, 30) - i * 86_400_000).toISOString(), tokens_used: i, token_quota: null, rpm_limit: null,
  }));
  await page.route(u => u.pathname === '/v1/keys', route => route.fulfill({ json: { data: keys } }));
  await page.goto('/keys');
  const rows = page.locator('[data-testid^="key-row-"]');
  await expect(rows).toHaveCount(50);
  await expect(rows.first(), 'the order they came in').toContainText('Key 60');
  await page.getByRole('button', { name: 'Spent' }).click();
  await expect(rows.first(), 'the dearest of all').toContainText('Key 01');
  await expect(rows).toHaveCount(50);
  await page.setViewportSize({ width: 1440, height: 800 });
  await page.getByRole('button', { name: 'Created' }).click();
  await expect(rows.first()).toContainText('Key 60');
  await page.getByRole('button', { name: 'Created' }).click();
  await expect(rows.first(), 'the oldest').toContainText('Key 01');
  await page.getByTestId('keys-show-all').click();
  await expect(rows).toHaveCount(60);
  await expect(rows.first()).toContainText('Key 01');
});

test('what was sent to a key’s webhook is read, and sent again, on a phone and beside a small window', async ({ page, browser }) => {
  const owner = await newOwner(page, 'Pocket Hooks Co');
  const { id } = await owner.call<{ id: string }>('POST', '/v1/keys', { name: 'hooked', scopes: 'generate', webhook_url: 'https://1.1.1.1/hook' });
  const attempt = {
    id: 'a1', key_id: id, generation_id: 'g1', delivery_id: 'd1', attempt_number: 3, status_code: 500, success: false, created_at: new Date().toISOString(),
    payload_json: '{}', response_body: 'upstream connect error or disconnect/reset before headers', error_message: null,
  };
  const state = await page.context().storageState();
  for (const [size, more] of [[{ width: 390, height: 844 }, { hasTouch: true, isMobile: true }], [{ width: 1024, height: 768 }, {}]] as const) {
    const context = await browser.newContext({ baseURL: DASHBOARD, viewport: size, storageState: state, ...more });
    const p = await context.newPage();
    await p.route(u => u.pathname === `/v1/keys/${id}/webhook-deliveries`, route => route.fulfill({ json: { data: [attempt], total: 1, page: 1, per_page: 20, total_pages: 1 } }));
    await p.goto(`/keys?key=${id}`);
    await p.getByTestId(`key-deliveries-${id}`).click();
    await expect(p.getByTestId('delivery-redeliver-d1')).toBeVisible();
    const panel = p.getByTestId(`key-deliveries-panel-${id}`);
    const [box, wider] = [(await panel.boundingBox())!, await panel.locator('.table-container').evaluate(el => el.scrollWidth - el.clientWidth)];
    expect.soft(wider, `what one would pull aside at ${size.width} px`).toBeLessThanOrEqual(1);
    expect.soft(box.x + box.width, `the end of its box at ${size.width} px`).toBeLessThanOrEqual(size.width);
    for (const said of ['try 3', '500', 'upstream connect error']) await expect.soft(p.getByTestId('delivery-row-a1')).toContainText(said, { timeout: 2_000 });
    await context.close();
  }
});
