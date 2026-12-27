import { test, expect } from '@playwright/test';
import { BACKEND, actsIn, newMember, newOwner, openKey, sent } from './support';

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
  await expect(page.getByTestId(`key-expires-${old.id}`)).toContainText(String(over.getFullYear()));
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
  const when = '2027-03-01T09:30';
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
    expect((await words.boundingBox())!.height, 'the box stands beside its words').toBeLessThan(2 * (await box.boundingBox())!.height);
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

  await expect(page.getByTestId('org-new-note'), 'the gateway’s keys are for the first').toContainText('vendor keys of its own');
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
    await expect(viewer.page.locator('.page-title')).toHaveText('API Keys');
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
