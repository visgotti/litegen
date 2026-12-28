import { test, expect, type Page } from '@playwright/test';
import { answers, brokenImage, newMember, newOwner, sent, withApiKey, type Owner } from './support';

// The request log (playwright.multitenant.config.ts): whose each request was,
// the list narrowed to one key, person or customer, and one request in full.

const CUP = { model: 'mock/image-gen', prompt: 'a cup' };
const image = (owner: Owner, data: object = CUP) => owner.call<{ id: string }>('POST', '/v1/images/generations', data);
const keyed = async (page: Page, key: string, headers: Record<string, string> = {}, data: object = CUP) => {
  const made = await page.request.post('/v1/images/generations', { headers: { authorization: `Bearer ${key}`, ...headers }, data });
  expect(made.ok(), await made.text()).toBe(true);
  return (await made.json() as { id: string }).id;
};
const newKey = (owner: Owner, name: string, more: object = {}) => owner.call<{ id: string; key: string }>('POST', '/v1/keys', { name, scopes: 'generate', ...more });
const rows = (page: Page) => page.locator('[data-testid^="logs-row-"]');

test('a request says who made it and for whom, and the list is narrowed to either', async ({ page }) => {
  const owner = await newOwner(page, 'Whose Co');
  const ios = await newKey(owner, 'iOS app');
  const forAlice = await keyed(page, ios.key, { 'x-litegen-end-user': 'alice', 'x-litegen-tags': 'spring' });
  const signedIn = await image(owner);
  const failed = await brokenImage(owner);
  await page.goto('/logs');
  const row = (id: string) => page.getByTestId(`logs-row-${id}`);
  await expect(row(forAlice)).toContainText('iOS app');
  await expect(row(forAlice)).toContainText('alice');
  await expect(row(signedIn.id)).toContainText(owner.email);
  await expect(row(failed)).toContainText('mock job failed');

  await page.getByTestId('logs-filter-key_id').selectOption({ label: 'iOS app' });
  await page.getByTestId('logs-filter-apply').click();
  await expect(page).toHaveURL(new RegExp(`key_id=${ios.id}`));
  await expect(rows(page)).toHaveCount(1);
  await expect(row(forAlice)).toBeVisible();
  await page.getByTestId('logs-filter-clear').click();
  await expect(rows(page)).toHaveCount(3);

  for (const [filter, value, id] of [['end_user', 'alice', forAlice], ['tag', 'spring', forAlice], ['id', failed, failed]]) {
    await page.getByTestId(`logs-filter-${filter}`).fill(value);
    await page.getByTestId('logs-filter-apply').click();
    await expect(rows(page), filter).toHaveCount(1);
    await expect(row(id)).toBeVisible();
    await page.getByTestId('logs-filter-clear').click();
    await expect(rows(page)).toHaveCount(3);
  }
  await page.getByTestId('logs-filter-user_id').selectOption({ label: owner.email });
  await page.getByTestId('logs-filter-status').selectOption('completed');
  await page.getByTestId('logs-filter-apply').click();
  await expect(row(signedIn.id)).toBeVisible();
  await expect(row(failed)).toHaveCount(0);
});

test('the filters offer what was asked for, a day may have a time, and a value of a link stands among them', async ({ page }) => {
  const owner = await newOwner(page, 'Offered Co');
  await image(owner);
  await image(owner, { model: 'mock/visual-image-gen', prompt: 'a cup' });
  const catalog = sent(page, ['GET'], /^\/v1\/models$/);
  await page.goto('/logs');
  await expect(page.getByTestId('logs-filter-model').locator('option')).toHaveText(['All', 'mock/image-gen', 'mock/visual-image-gen']);
  await expect(page.getByTestId('logs-filter-provider').locator('option')).toHaveText(['All', 'mock']);
  expect(catalog, 'not the hundreds of models that could be').toEqual([]);

  await page.getByTestId('logs-filter-from').fill('2026-10-01');
  await page.getByTestId('logs-filter-from-time').fill('09:05');
  await page.getByTestId('logs-filter-to').fill('2026-10-01');
  await page.getByTestId('logs-filter-to-time').fill('09:06');
  const asked = page.waitForRequest(r => new URL(r.url()).pathname === '/v1/logs' && r.url().includes('from='));
  await page.getByTestId('logs-filter-apply').click();
  const { searchParams } = new URL((await asked).url());
  expect([searchParams.get('from'), searchParams.get('to')]).toEqual([new Date('2026-10-01T09:05').toISOString(), new Date('2026-10-01T09:06:59.999').toISOString()]);
  await page.reload();
  await expect(page.getByTestId('logs-filter-from-time')).toHaveValue('09:05');

  await page.goto('/logs?model=vendor/old-model');
  await expect(page.getByTestId('logs-filter-model')).toHaveValue('vendor/old-model');
});

test('the panel says first whose a request was, and leads to their key, their requests and what they spent', async ({ page, context }) => {
  const owner = await newOwner(page, 'Panel Co');
  const ios = await newKey(owner, 'iOS app');
  const id = await keyed(page, ios.key, { 'x-litegen-end-user': 'cust/1', 'x-litegen-tags': 'spring,web' });
  const failed = await brokenImage(owner);
  await page.goto(`/logs?log=${id}`);
  const summary = page.getByTestId('trace-summary');
  for (const said of ['iOS app', owner.email, 'cust/1', 'spring, web', 'mock/image-gen', 'completed']) await expect(summary).toContainText(said);
  await expect(summary.getByRole('link', { name: 'iOS app' })).toHaveAttribute('href', `/keys?key=${ios.id}`);
  await expect(page.getByTestId('trace-key-requests')).toHaveAttribute('href', `/logs?key_id=${ios.id}`);
  await expect(page.getByTestId('trace-key-spend')).toHaveAttribute('href', `/spend?key_id=${ios.id}`);
  await expect(page.getByTestId('trace-end-user-spend')).toHaveAttribute('href', '/spend?end_user=cust%2F1');
  await context.grantPermissions(['clipboard-read', 'clipboard-write']);
  await page.getByTestId('trace-copy-id').click();
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(id);
  await page.getByTestId('trace-end-user-requests').click();
  await expect(page.getByTestId('trace-panel'), 'the list behind it is another').toHaveCount(0);
  await expect(rows(page)).toHaveCount(1);

  // Why it failed stands there whichever tab was open last.
  await page.getByTestId(`logs-row-${id}`).click();
  await page.getByTestId('trace-tab-prompt').click();
  await page.goto(`/logs?log=${failed}`);
  await expect(page.getByTestId('trace-tab-prompt')).toHaveAttribute('aria-selected', 'true');
  await expect(summary).toContainText('mock job failed');
});

test('a request made elsewhere comes with Refresh, and by itself while the list is live', async ({ page }) => {
  const owner = await newOwner(page, 'Live Co');
  await page.goto('/logs');
  await expect(page.getByTestId('logs-empty')).toBeVisible();
  await image(owner);
  await page.getByTestId('logs-refresh').click();
  await expect(rows(page)).toHaveCount(1);
  await page.getByTestId('logs-live').check();
  await image(owner);
  await expect(rows(page)).toHaveCount(2, { timeout: 15_000 });
});

test('every column of the log is in view on a small laptop', async ({ page }) => {
  await page.setViewportSize({ width: 1152, height: 800 });
  const owner = await newOwner(page, 'Narrow Co');
  const long = await newKey(owner, 'Marketing site (Next.js) – production – eu-west-1');
  await keyed(page, long.key, { 'x-litegen-end-user': 'customer-with-a-long-id-of-its-own-000000042' });
  await brokenImage(owner);
  await page.goto('/logs');
  await expect(rows(page)).toHaveCount(2);
  const hidden = await page.locator('.table-container').evaluate(el => el.scrollWidth - el.clientWidth);
  expect(hidden, 'nothing to scroll sideways for').toBeLessThanOrEqual(0);
});

test('whoever can make no request is told that, not shown an empty list of their own', async ({ page, browser }) => {
  const owner = await newOwner(page, 'Viewer Co');
  await image(owner);
  const viewer = await newMember(browser, owner, 'viewer');
  try {
    for (const path of ['/logs', '/generations']) {
      await viewer.page.goto(path);
      await expect(viewer.page.getByTestId('own-only-note'), path).toContainText('Your role makes no requests');
    }
  } finally {
    await viewer.close();
  }
});

test('a Member’s key is told that it finds only that Member’s, on both lists; one that finds everybody’s is told nothing', async ({ page, browser }) => {
  const owner = await newOwner(page, 'Whose Key Co');
  await image(owner);
  const member = await newMember(browser, owner, 'member');
  try {
    await member.call('POST', '/v1/images/generations', CUP);
    const theirs = await member.call<{ key: string }>('POST', '/v1/keys', { name: 'script', scopes: 'generate,read' });
    const app = await withApiKey(browser, theirs.key);
    for (const [path, rows] of [['/logs', 'logs-row-'], ['/generations', 'gen-row-']]) {
      await app.goto(path);
      await expect(app.getByTestId('own-only-note'), path).toContainText('whoever this key belongs to');
      await expect(app.locator(`[data-testid^="${rows}"]`), path).toHaveCount(1);
    }
    await app.context().close();
    // One of the Owner's that only manages reads no generation, and everybody's requests all the same.
    for (const [scopes, paths] of [['read', ['/logs', '/generations']], ['admin', ['/logs']]] as const) {
      const all = await withApiKey(browser, (await newKey(owner, scopes, { scopes })).key);
      for (const path of paths) {
        await all.goto(path);
        await expect(all.locator('[data-testid^="logs-row-"], [data-testid^="gen-row-"]'), `${scopes} ${path}`).toHaveCount(2);
        await expect(all.getByTestId('own-only-note'), `${scopes} ${path}`).toHaveCount(0);
      }
      await all.context().close();
    }
  } finally {
    await member.close();
  }
});

test('a key that only manages opens a request, reads what the log has of it, and asks for nothing it may not read', async ({ page, browser }) => {
  const owner = await newOwner(page, 'Manages Co');
  const drawn = await image(owner, { model: 'mock/visual-image-gen', prompt: 'a kite' });
  const clip = await owner.call<{ id: string }>('POST', '/v1/videos/generations', { model: 'mock/visual-video-gen', prompt: 'a slow tide' });
  await expect.poll(async () => (await owner.call<{ status: string }>('GET', `/v1/generations/${clip.id}`)).status, { timeout: 20_000 }).toBe('completed');
  const ops = await withApiKey(browser, (await newKey(owner, 'Ops', { scopes: 'admin' })).key);
  const refused: string[] = [];
  ops.on('response', r => { if (r.status() >= 400) refused.push(`${new URL(r.url()).pathname} ${r.status()}`); });
  const answered = answers(ops);
  await ops.goto(`/logs?log=${clip.id}`);
  await expect(ops.getByTestId('trace-visual-elsewhere')).toContainText(/scope/);
  await answered();
  await expect(ops.locator('.notice-bad')).toHaveCount(0);
  await ops.getByTestId('trace-tab-prompt').click();
  await expect(ops.getByTestId('trace-prompt-text')).toHaveText('a slow tide');
  // Of a picture the log has the address.
  await ops.getByTestId('trace-tab-visual').click();
  await ops.goto(`/logs?log=${drawn.id}`);
  await expect.poll(() => ops.getByTestId('trace-visual-image').evaluate((el: HTMLImageElement) => el.complete && el.naturalWidth > 0)).toBe(true);
  await expect(ops.getByTestId('trace-visual-open')).toBeVisible();
  await answered();
  expect(refused).toEqual([]);
  await ops.context().close();
});

test('a request of another application opens from a link and from the audit log, says whose it is, and can be made again', async ({ page, browser }) => {
  const owner = await newOwner(page, 'Elsewhere Co');
  const { id: second } = await owner.call<{ id: string }>('POST', `/v1/orgs/${owner.org}/apps`, { name: 'Storefront' });
  const there = { 'x-litegen-app-id': second };
  const { id } = await owner.call<{ id: string }>('POST', '/v1/images/generations', { model: 'mock/visual-image-gen', prompt: 'made elsewhere' }, there);
  const seen = async () => {
    for (const said of ['Storefront', owner.email, 'mock/visual-image-gen', 'completed']) await expect(page.getByTestId('trace-summary')).toContainText(said);
    await expect(page.getByTestId('trace-panel').getByRole('alert')).toHaveCount(0);
    await page.getByTestId('trace-tab-prompt').click();
    await expect(page.getByTestId('trace-prompt-text')).toHaveText('made elsewhere');
  };
  await page.goto(`/logs?log=${id}`);
  await seen();
  await page.getByTestId('trace-playground').click();
  await expect(page.getByTestId('playground-request')).toContainText(id);
  await expect(page.getByTestId('playground-prompt')).toHaveValue('made elsewhere');
  await expect(page.getByTestId('playground-request-error')).toHaveCount(0);

  await owner.call('DELETE', `/v1/generations/${id}`, undefined, there);
  await page.goto('/audit');
  await page.locator('[data-testid^="audit-row-"]').filter({ hasText: 'generation' }).first().click();
  await page.locator('[data-testid^="audit-detail-"]').locator(`a[href="/logs?log=${id}"]`).click();
  await expect(page.getByTestId('trace-summary')).toContainText('Storefront');

  // A key is held to its application, and what there is none of is still said.
  const key = await withApiKey(browser, (await newKey(owner, 'web', { scopes: 'generate,read' })).key);
  await key.goto(`/logs?log=${id}`);
  await expect(key.getByTestId('trace-log-error')).toContainText('not found');
  await key.context().close();
  await page.goto('/logs?log=litegen-img-00000000-0000-0000-0000-00000000dead');
  await expect(page.getByTestId('trace-log-error')).toContainText('not found');
});
