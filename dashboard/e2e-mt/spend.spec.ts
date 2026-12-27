import fs from 'node:fs';
import { test, expect, type Locator, type Page } from '@playwright/test';
import { BACKEND, newMember, newOwner, type Owner } from './support';

// Spend (playwright.multitenant.config.ts): asked one question after another by
// pressing its rows, linked to, taken along as a file, and each charge in full.

const DEAR = { model: 'mock/expensive-image', prompt: 'dear' };
const CLIP = { model: 'mock/expensive-video', prompt: 'a tide' };
const newKey = (owner: Owner, name: string, headers: Record<string, string> = {}) => (
  owner.call<{ id: string; key: string }>('POST', '/v1/keys', { name, scopes: 'generate' }, headers));
async function spend(page: Page, key: string, kind: 'images' | 'videos' = 'images', headers: Record<string, string> = {}): Promise<string> {
  const made = await page.request.post(`${BACKEND}/v1/${kind}/generations`, { headers: { authorization: `Bearer ${key}`, ...headers }, data: kind === 'images' ? DEAR : CLIP });
  expect(made.ok(), await made.text()).toBe(true);
  return ((await made.json()) as { id: string }).id;
}
const rows = (page: Page) => page.getByTestId('spend-report-row');
const today = () => new Date().toISOString().slice(0, 10);

test('a press on a row asks for it alone and goes on to the next question; it stands in the address, and is taken back', async ({ page }) => {
  const owner = await newOwner(page, 'Drill Co');
  const [ios, batch] = [await newKey(owner, 'iOS app'), await newKey(owner, 'Nightly batch')];
  await spend(page, ios.key);
  await spend(page, ios.key, 'videos');
  await spend(page, batch.key);
  await page.goto('/spend');
  await expect(page.getByTestId('spend-total')).toHaveText('$10.50');
  await page.getByTestId('spend-group-by').selectOption('key');
  await expect(rows(page)).toHaveCount(2);
  await expect(rows(page).first(), 'the dearest first').toContainText('iOS app');
  await rows(page).first().click();

  await expect(page.getByTestId('spend-chip-key_id')).toContainText('iOS app');
  await expect(page).toHaveURL(new RegExp(`key_id=${ios.id}`));
  await expect(page.getByTestId('spend-group-by')).toHaveValue('model');
  await expect(rows(page)).toHaveCount(2);
  await expect(page.getByTestId('spend-total')).toHaveText('$5.50');
  await rows(page).filter({ hasText: 'mock/expensive-video' }).click();
  await expect(page.getByTestId('spend-group-by')).toHaveValue('day');
  await expect(rows(page)).toHaveCount(1);
  await expect(rows(page)).toContainText(today());
  await expect(page.getByTestId('over-time-cost').locator('.bar')).toHaveCount(1);

  await page.reload();
  await expect(page.getByTestId('spend-chip-key_id'), 'a colleague sees the same').toContainText('iOS app');
  await expect(page.getByTestId('spend-filter-model')).toHaveValue('mock/expensive-video');
  await expect(page.getByTestId('spend-total')).toHaveText('$0.50');
  await page.getByTestId('spend-chip-key_id').getByRole('button').click();
  await expect(page.getByTestId('spend-chip-key_id')).toHaveCount(0);
  await expect(page).not.toHaveURL(/key_id=/);
  await page.goBack();
  await expect(page.getByTestId('spend-chip-key_id')).toBeVisible();
});

test('on a phone a table has the amount beside the name: nothing has to be pulled into view', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  const owner = await newOwner(page, 'Pocket Co');
  const key = await owner.call<{ id: string; key: string }>('POST', '/v1/keys', { name: 'Production web app', scopes: 'generate', token_quota: 25 });
  await owner.call('PUT', `/v1/keys/${key.id}/limits`, { max_budget_usd: 90 });
  await spend(page, key.key);
  const sees = async (row: Locator, amount: string | RegExp) => {
    await row.scrollIntoViewIfNeeded();
    await expect(row.getByText(amount).first(), String(amount)).toBeInViewport({ ratio: 1 });
  };
  await page.goto('/spend?group=key');
  await sees(rows(page).first(), '$5.00');
  await page.goto('/');
  await sees(page.getByTestId('overview-provider-mock'), '$5.00');
  await sees(page.getByTestId('overview-model-mock/expensive-image'), '$5.00');
  await sees(page.getByTestId(`overview-quota-row-${key.id}`), '$5.00 / $25.00');
  await page.goto('/budgets');
  await sees(page.getByTestId('limits-row-key'), /of \$90\.00/);
});

test.describe('far from Greenwich', () => {
  test.use({ timezoneId: 'Asia/Kolkata' });
  test('an hour leads to its requests, whose log is in the time of whoever reads it', async ({ page }) => {
    const owner = await newOwner(page, 'Hours Co');
    await owner.call('POST', '/v1/images/generations', DEAR);
    await page.goto(`/spend?from=${today()}&to=${today()}&group=hour`);
    await page.getByTestId('over-time-requests').getByRole('link', { name: /: 1 request,/ }).click();
    await expect(page).toHaveURL(/\/logs\?/);
    await expect(page.locator('[data-testid^="logs-row-"]')).toHaveCount(1);
  });
});

test('the days people ask for are one press, a day is seen by its hours, and an emptied date means from the beginning', async ({ page }) => {
  const owner = await newOwner(page, 'Days Co');
  await owner.call('POST', '/v1/images/generations', DEAR);
  const asked = () => page.waitForRequest(r => new URL(r.url()).pathname === '/v1/spend/report' && new URL(r.url()).searchParams.get('group_by') !== 'provider').then(r => new URL(r.url()).searchParams);
  await page.goto('/spend');
  await expect(rows(page)).toHaveCount(1);
  let query = asked();
  await page.getByRole('button', { name: 'This month' }).click();
  expect([(await query).get('from'), (await query).get('to')]).toEqual([`${today().slice(0, 7)}-01`, today()]);
  await expect(page.getByRole('button', { name: 'This month' })).toHaveAttribute('aria-pressed', 'true');
  await rows(page).first().click();
  await expect(page.getByTestId('spend-group-by')).toHaveValue('model');
  await page.getByTestId('spend-group-by').selectOption('hour');
  await expect(page.getByTestId('over-time-requests').getByRole('link')).toHaveCount(24);

  await page.getByTestId('spend-filter-from').fill('');
  query = asked();
  await page.getByTestId('spend-filter-apply').click();
  expect((await query).get('from')).toBeNull();
  await page.reload();
  await expect(page.getByTestId('spend-filter-from')).toHaveValue('');
});

test('a charge opens in full, another application’s too, and says whose it was', async ({ page }) => {
  const owner = await newOwner(page, 'Two Apps Co');
  const { id: second } = await owner.call<{ id: string }>('POST', `/v1/orgs/${owner.org}/apps`, { name: 'Storefront' });
  const there = { 'x-litegen-app-id': second };
  const id = await spend(page, (await newKey(owner, 'shop key', there)).key, 'images', { 'x-litegen-end-user': 'cust_9' });
  await page.goto('/spend');
  const row = page.getByTestId(`spend-log-row-${id}`);
  for (const said of ['shop key', 'cust_9', 'Storefront', '$5.00']) await expect(row).toContainText(said);
  await row.click();
  await expect(page.getByTestId('trace-summary')).toContainText('shop key');
  await page.getByTestId('trace-tab-prompt').click();
  await expect(page.getByTestId('trace-prompt-text'), 'read in the application it was made in').toHaveText('dear');
});

test('the report goes along as a file, with every group, and shows the dearest first where they are many', async ({ page }) => {
  await newOwner(page, 'File Co');
  const data = Array.from({ length: 40 }, (_, i) => ({ group: `cust_${i}`, name: i === 0 ? 'Jane, & Co' : null, requests: 1, failed_requests: 0, cost_usd: 40 - i }));
  await page.route(u => u.pathname === '/v1/spend/report' && u.searchParams.get('group_by') === 'end_user', route => (
    route.fulfill({ json: { group_by: 'end_user', data, total_requests: 40, total_cost_usd: 820, truncated: false } })));
  await page.goto('/spend?group=end_user');
  await expect(rows(page)).toHaveCount(31);
  await expect(rows(page).first()).toContainText('cust_0 (Jane, & Co)');
  const file = page.waitForEvent('download');
  await page.getByTestId('spend-export-csv').click();
  const saved = await file;
  expect(saved.suggestedFilename()).toMatch(/^spend-\d{8}\.csv$/);
  const lines = fs.readFileSync((await saved.path())!, 'utf8').trim().split('\r\n');
  expect(lines.slice(0, 2)).toEqual(['end_user,name,requests,failed_requests,cost_usd', 'cust_0,"Jane, & Co",1,0,40']);
  expect(lines).toHaveLength(41);
  await page.getByTestId('spend-show-all').click();
  await expect(rows(page)).toHaveCount(40);
});

test('a Member sees what every key cost, and the names of their own', async ({ page, browser }) => {
  const owner = await newOwner(page, 'Members Spend Co');
  const theirs = await newKey(owner, 'the owner’s');
  await spend(page, theirs.key);
  const member = await newMember(browser, owner, 'member');
  try {
    const mine = await member.call<{ id: string; key: string }>('POST', '/v1/keys', { name: 'mine', scopes: 'generate' });
    await spend(member.page, mine.key);
    await member.page.goto('/spend?group=key');
    await expect(rows(member.page)).toHaveCount(2);
    await expect(rows(member.page).filter({ hasText: 'mine' })).toHaveCount(1);
    await expect(rows(member.page).filter({ hasText: `key ${theirs.id.slice(0, 8)}…` })).toHaveCount(1);
  } finally {
    await member.close();
  }
});
