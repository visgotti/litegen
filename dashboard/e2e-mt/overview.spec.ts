import { test, expect } from '@playwright/test';
import { brokenImage, newMember, newOwner, sent, withApiKey } from './support';

// The Overview (playwright.multitenant.config.ts): what was asked for and what
// it cost, over time, by provider and by model, whose quota ends first, and the
// way from each figure to the requests it counts.

const DEAR = { model: 'mock/expensive-image', prompt: 'dear' };
const HOUR = 3_600_000;

test('requests and cost stand over time, by the day or the last 24 hours by the hour, and a bar leads to what it counts', async ({ page }) => {
  const owner = await newOwner(page, 'Over Time Co');
  await owner.call('POST', '/v1/images/generations', DEAR);
  await brokenImage(owner);
  const report = () => page.waitForRequest(r => new URL(r.url()).pathname === '/v1/spend/report').then(r => new URL(r.url()).searchParams);
  let asked = report();
  await page.goto('/');
  const days = await asked;
  expect([days.get('group_by'), days.get('app_id')]).toEqual(['day', owner.app]);
  // Whole days, as the report counts them: today and the 29 before it.
  const today = Math.floor(Date.now() / (24 * HOUR)) * 24 * HOUR;
  expect(Date.parse(days.get('from')!)).toBe(today - 29 * 24 * HOUR);
  const bars = page.getByTestId('over-time-requests').getByRole('link');
  await expect(bars).toHaveCount(30);
  await expect(bars.last()).toHaveAccessibleName(/: 2 requests, 1 failed, \$5\.00$/);
  await expect(page.getByTestId('over-time-cost').locator('.bar'), 'one day cost something').toHaveCount(1);

  asked = report();
  await page.getByTestId('overview-period').selectOption('1');
  expect((await asked).get('group_by')).toBe('hour');
  await expect(bars).toHaveCount(24);
  await expect(bars.last()).toHaveAccessibleName(/: 2 requests, 1 failed, \$5\.00$/);
  await page.reload();
  await expect(page.getByTestId('overview-period'), 'the period stands in the address').toHaveValue('1');

  // One stop for the keyboard, then its arrows, with the figures on screen.
  await bars.last().focus();
  await expect(page.locator('.plot-tip')).toContainText('$5.00');
  await page.keyboard.press('ArrowLeft');
  await expect(bars.nth(22)).toBeFocused();
  await expect(page.locator('.plot-tip')).toContainText('0 requests');
  await page.keyboard.press('End');
  await page.keyboard.press('Enter');
  await expect(page).toHaveURL(/\/logs\?from=/);
  await expect(page.locator('[data-testid^="logs-row-"]')).toHaveCount(2);
});

test('the failed requests, a provider and a model lead to theirs in the log', async ({ page }) => {
  const owner = await newOwner(page, 'Leads Co');
  await owner.call('POST', '/v1/images/generations', DEAR);
  const broken = await brokenImage(owner);
  const rows = page.locator('[data-testid^="logs-row-"]');
  await page.goto('/');
  await page.getByRole('link', { name: /1 failed$/ }).click();
  await expect(page).toHaveURL(/\/logs\?.*status=failed/);
  await expect(rows).toHaveCount(1);
  await expect(page.getByTestId(`logs-row-${broken}`)).toBeVisible();

  await page.goto('/');
  const mock = page.getByTestId('overview-provider-mock');
  await expect(mock).toContainText('$5.00');
  await mock.getByRole('link', { name: '1 (50%)' }).click();
  await expect(page).toHaveURL(/provider=mock/);
  await expect(rows).toHaveCount(1);

  await page.goto('/');
  await page.getByTestId('overview-model-mock/expensive-image').getByRole('link').click();
  await expect(page).toHaveURL(/model=mock%2Fexpensive-image/);
  await expect(rows).toHaveCount(1);
});

test('the quota nearest its end stands first, and leads to its key', async ({ page }) => {
  const owner = await newOwner(page, 'Quota Co');
  const key = (name: string, token_quota?: number) => owner.call<{ id: string; key: string }>('POST', '/v1/keys', { name, scopes: 'generate', token_quota });
  const plenty = await key('plenty', 1000);
  const nearly = await key('nearly', 5.01);
  await key('without');
  for (const { key: secret } of [plenty, nearly]) {
    expect((await page.request.post('/v1/images/generations', { headers: { authorization: `Bearer ${secret}` }, data: DEAR })).ok()).toBe(true);
  }
  await page.goto('/');
  const rows = page.locator('[data-testid^="overview-quota-row-"]');
  await expect(rows).toHaveCount(2);
  await expect(rows.first()).toContainText('nearly');
  await rows.first().getByRole('link').click();
  await expect(page).toHaveURL(new RegExp(`/keys\\?key=${nearly.id}$`));
});

test('Live reads again while somebody looks, and asks nothing for a tab in the background', async ({ page }) => {
  await newOwner(page, 'Hidden Co');
  await page.addInitScript(() => {
    let hidden = false;
    Object.defineProperty(document, 'hidden', { get: () => hidden });
    Object.assign(window, { turn: (now: boolean) => { hidden = now; document.dispatchEvent(new Event('visibilitychange')); } });
  });
  const turn = (hidden: boolean) => page.evaluate(h => (window as unknown as { turn: (h: boolean) => void }).turn(h), hidden);
  await page.goto('/');
  await expect(page.locator('.stat-card').first()).toBeVisible();
  const again = page.waitForRequest(r => new URL(r.url()).pathname === '/v1/stats');
  await page.getByTestId('overview-live').check();
  await again;
  await page.waitForLoadState('networkidle');
  await turn(true);
  const asked = sent(page, ['GET'], /^\/v1\/(stats|spend\/report|keys)$/);
  await page.waitForTimeout(6500);
  expect(asked, 'nobody looks').toEqual([]);
  await turn(false);
  await expect.poll(() => [...new Set(asked)].length, 'somebody does').toBe(3);
});

test('the success rate leaves out what still runs and what was cancelled', async ({ page }) => {
  const owner = await newOwner(page, 'Rate Co');
  const rate = page.locator('.stat-card').filter({ hasText: 'Success rate' }).locator('.value');
  const video = () => owner.call<{ id: string }>('POST', '/v1/videos/generations', { model: 'mock/held-video', prompt: 'a tide' });
  const [running, stopped] = [await video(), await video()];
  await owner.call('PATCH', `/v1/generations/${stopped.id}`, { status: 'cancelled' });
  await page.goto('/');
  await expect(rate, 'nothing has ended by itself yet').toHaveText('—');
  await owner.call('POST', '/v1/images/generations', { model: 'mock/image-gen', prompt: 'a cup' });
  await page.getByTestId('overview-refresh').click();
  await expect(rate).toHaveText('100%');
  await owner.call('PATCH', `/v1/generations/${running.id}`, { status: 'cancelled' });
});

test('whoever signs in with an API key sees what it may still spend and what else holds it; nobody else is shown that', async ({ page, browser }) => {
  const owner = await newOwner(page, 'Key Holder Co');
  await owner.call('PUT', `/v1/orgs/${owner.org}/limits`, { max_budget_usd: 1000 });
  await owner.call('PUT', `/v1/orgs/${owner.org}/allowed-models`, { mode: 'select', models: ['mock/expensive-image', 'mock/image-gen'] });
  const made = await owner.call<{ key: string }>('POST', '/v1/keys', {
    name: 'web', scopes: 'generate,read', token_quota: 25, rpm_limit: 60, limits: { max_budget_usd: 90, budget_duration: '1mo' },
  });
  expect((await page.request.post('/v1/images/generations', { headers: { authorization: `Bearer ${made.key}` }, data: DEAR })).ok()).toBe(true);
  const app = await withApiKey(browser, made.key);
  await app.goto('/');
  const mine = app.getByTestId('overview-key');
  for (const said of ['$5.00 of $25.00', '60', /\$5\.00 of \$90\.00 · Monthly · resets in/, '$5.00 of $1,000.00']) await expect(mine).toContainText(said);
  await expect(mine).toContainText('some models only');
  await expect(mine.getByRole('link', { name: 'Models' })).toHaveAttribute('href', '/models');
  await app.context().close();

  const plain = await withApiKey(browser, (await owner.call<{ key: string }>('POST', '/v1/keys', { name: 'reports', scopes: 'read' })).key);
  await plain.goto('/');
  await expect(plain.getByTestId('overview-key')).toContainText('no cap');
  await plain.context().close();

  await page.goto('/');
  await expect(page.locator('.stat-card').first()).toBeVisible();
  await page.waitForLoadState('networkidle');
  await expect(page.getByTestId('overview-key'), 'a person is no key').toHaveCount(0);
});

test('for whoever reads only their own requests the figures lead to Spend, which has every one they count', async ({ page, browser }) => {
  const owner = await newOwner(page, 'Everybody’s Figures Co');
  // Another application's, which none of these figures counts.
  const { id: second } = await owner.call<{ id: string }>('POST', `/v1/orgs/${owner.org}/apps`, { name: 'Staging' });
  await owner.call('POST', '/v1/images/generations', DEAR, { 'x-litegen-app-id': second });
  const made = await Promise.all([1, 2].map(() => owner.call<{ id: string }>('POST', '/v1/images/generations', DEAR)));
  const failed = await brokenImage(owner);
  const [member, viewer] = [await newMember(browser, owner, 'member'), await newMember(browser, owner, 'viewer')];
  try {
    const own = await member.call<{ id: string }>('POST', '/v1/images/generations', { model: 'mock/image-gen', prompt: 'mine' });
    const theirs = await member.call<{ key: string }>('POST', '/v1/keys', { name: 'script', scopes: 'generate,read' });
    const script = await withApiKey(browser, theirs.key);
    const all = [...made.map(m => m.id), failed, own.id];
    for (const p of [member.page, viewer.page, script]) {
      const leads = async (link: import('@playwright/test').Locator, ids: string[]) => {
        await p.goto('/');
        await link.click();
        await expect(p.getByTestId('spend-requests')).toHaveText(String(ids.length));
        const rows = p.locator('[data-testid^="spend-log-row-"]');
        await expect(rows).toHaveCount(ids.length);
        for (const id of ids) await expect(p.getByTestId(`spend-log-row-${id}`)).toBeVisible();
      };
      await leads(p.locator('a.stat-card').filter({ hasText: 'Requests' }), all);
      await leads(p.locator('a.stat-card').filter({ hasText: '1 failed' }), [failed]);
      await leads(p.getByTestId('overview-provider-mock').getByRole('link', { name: 'mock' }), all);
      await leads(p.getByTestId('overview-provider-mock').getByRole('link', { name: '1 (25%)' }), [failed]);
      await leads(p.getByTestId('overview-model-mock/expensive-image').getByRole('link'), made.map(m => m.id));
      await expect(p.getByTestId('spend-chip-times')).toContainText('Since:');
    }
    await script.context().close();
  } finally {
    await member.close();
    await viewer.close();
  }
  // Whoever reads everybody's stays with the log.
  await page.goto('/');
  await page.locator('a.stat-card').filter({ hasText: 'Requests' }).click();
  await expect(page).toHaveURL(/\/logs\?from=/);
});
