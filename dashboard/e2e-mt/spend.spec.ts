import fs from 'node:fs';
import { test, expect, type Locator, type Page } from '@playwright/test';
import { BACKEND, dayText, dialog, hourText, newMember, newOwner, type Owner } from './support';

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
const charges = (page: Page) => page.locator('[data-testid^="spend-log-row-"]');
const today = () => new Date().toISOString().slice(0, 10);
const thisHour = () => new Date(Math.floor(Date.now() / 3_600_000) * 3_600_000);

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
  await expect(rows(page)).toContainText(dayText(new Date(), 'UTC'));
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
  test('an hour leads to its requests, and is said in the time of whoever reads it', async ({ page }) => {
    const owner = await newOwner(page, 'Hours Co');
    await owner.call('POST', '/v1/images/generations', DEAR);
    await page.goto(`/spend?from=${today()}&to=${today()}&group=hour`);
    await page.getByTestId('over-time-requests').getByRole('link', { name: /: 1 request,/ }).click();
    await expect(page.locator('[data-testid^="spend-log-row-"]')).toHaveCount(1);
    await expect(page.getByTestId('spend-chip-times')).toContainText(`Hour: ${hourText(thisHour(), 'Asia/Kolkata')}`);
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

test('what a deleted application cost stays in the reports, apart from what had no key, and there is nothing of it to open', async ({ page }) => {
  const owner = await newOwner(page, 'Gone Co');
  const { id: old } = await owner.call<{ id: string }>('POST', `/v1/orgs/${owner.org}/apps`, { name: 'Old shop' });
  await spend(page, (await newKey(owner, 'old key', { 'x-litegen-app-id': old })).key);
  await owner.call('POST', '/v1/images/generations', DEAR);

  await page.goto('/organization');
  await page.getByTestId(`app-delete-${old}`).click();
  await expect(dialog(page), 'what becomes of the jobs under way').toContainText(/still running is cancelled.*price/);
  await expect(dialog(page), 'and of what the others cost').toContainText('spend reports');
  await page.getByTestId('confirm-ok').click();
  await expect(page.getByTestId(`app-row-${old}`)).toHaveCount(0);

  await page.goto('/spend?group=key');
  await expect(page.getByTestId('spend-total')).toHaveText('$10.00');
  await expect(rows(page)).toHaveCount(2);
  await expect(rows(page).filter({ hasText: 'no key: signed in' })).toContainText('$5.00');
  const gone = rows(page).filter({ hasText: 'deleted applications' });
  await expect(gone).toContainText('$5.00');
  await expect(gone.getByRole('button'), 'nobody knows whose they were').toHaveCount(0);
  // Of a day they are counted with the others.
  await page.getByTestId('spend-group-by').selectOption('day');
  await expect(rows(page)).toHaveCount(1);
  await expect(rows(page)).toContainText('$10.00');
  // The log has one of the two that are counted, and the page says what became of the other.
  await expect(page.getByTestId('spend-requests')).toHaveText('2');
  await expect(charges(page)).toHaveCount(1);
  await expect(page.getByTestId('spend-log-gone')).toHaveText(/^1 more request was made in an application that was deleted since: what it cost is kept, the request is not/);
  // Where only such are counted, "no requests" would say the opposite.
  await owner.call('DELETE', `/v1/apps/${owner.app}`);
  await page.goto('/spend');
  await expect(page.getByTestId('spend-requests')).toHaveText('2');
  await expect(page.getByTestId('spend-log-gone')).toContainText('2 requests were made in applications that were deleted since');
  await expect(page.getByText('No requests in this time')).toHaveCount(0);
  // Of another time there are none in either.
  await page.goto('/spend?from=2026-01-01&to=2026-01-02');
  await expect(page.getByTestId('spend-log-empty')).toHaveText('No requests in this time.');
  await expect(page.getByTestId('spend-log-gone')).toHaveCount(0);
});

test('an hour leads to the requests it counts, whatever application made them, and it stands in the address', async ({ page }) => {
  const owner = await newOwner(page, 'Hours Elsewhere Co');
  const { id: preview } = await owner.call<{ id: string }>('POST', `/v1/orgs/${owner.org}/apps`, { name: 'Preview' });
  const there = await spend(page, (await newKey(owner, 'preview key', { 'x-litegen-app-id': preview })).key);
  // The same hour's of the application one acts in, which are others.
  for (let n = 0; n < 3; n++) await owner.call('POST', '/v1/images/generations', { model: 'mock/image-gen', prompt: 'here' });
  await page.goto(`/spend?from=${today()}&to=${today()}&group=hour&app_id=${preview}`);
  const bar = page.getByTestId('over-time-requests').getByRole('link', { name: /: 1 request, 0 failed, \$5\.00$/ });
  await bar.click();
  await expect(page.getByTestId('spend-requests')).toHaveText('1');
  await expect(page.getByTestId('spend-total')).toHaveText('$5.00');
  await expect(charges(page)).toHaveCount(1);
  await expect(page.getByTestId(`spend-log-row-${there}`)).toBeVisible();
  const chip = page.getByTestId('spend-chip-times');
  await expect(chip).toContainText(`Hour: ${hourText(thisHour())}`);
  await expect(page.getByTestId('spend-filter-from'), 'the fields say its day').toHaveValue(today());
  await page.reload();
  await expect(chip).toBeVisible();
  await expect(charges(page)).toHaveCount(1);

  // Another question of the same hour, by the row that says its day: it stays that hour.
  await page.getByTestId('spend-group-by').selectOption('day');
  await rows(page).first().click();
  await expect(chip).toContainText(hourText(thisHour()));
  // The whole day again.
  await chip.getByRole('button').click();
  await expect(chip).toHaveCount(0);
  await expect(page).toHaveURL(new RegExp(`from=${today()}`));
  await expect(page.getByTestId('spend-chip-app_id'), 'and still that application').toContainText('Preview');

  // By the hour a row can be pressed as well as a bar.
  await page.getByTestId('spend-chip-app_id').getByRole('button').click();
  await expect(page.getByTestId('spend-chip-app_id')).toHaveCount(0);
  await page.getByTestId('spend-group-by').selectOption('hour');
  await rows(page).filter({ hasText: hourText(thisHour()) }).click();
  await expect(page.getByTestId('spend-requests')).toHaveText('4');
  await expect(charges(page)).toHaveCount(4);
});

test('an open request stands in the address: the way back closes it first, and a link opens it', async ({ page }) => {
  const owner = await newOwner(page, 'Way Back Co');
  const { id } = await owner.call<{ id: string }>('POST', '/v1/images/generations', DEAR);
  await page.goto('/');
  await page.getByTestId('nav-spend').click();
  await rows(page).first().click();
  await expect(page.getByTestId('spend-group-by')).toHaveValue('model');
  await page.getByTestId(`spend-log-row-${id}`).click();
  const panel = page.getByTestId('trace-panel');
  await expect(panel).toBeVisible();
  await expect(page).toHaveURL(new RegExp(`log=${id}`));
  await page.goBack();
  await expect(panel).toHaveCount(0);
  await expect(page.getByTestId('spend-group-by'), 'the page behind it is as it was').toHaveValue('model');
  await expect(page).toHaveURL(new RegExp(`from=${today()}`));
  await page.goForward();
  await expect(panel).toBeVisible();
  await page.reload();
  await expect(page.getByTestId('trace-summary')).toContainText('mock/expensive-image');
  await page.getByTestId('trace-panel-close').click();
  await expect(panel).toHaveCount(0);
  await expect(page).toHaveURL(new RegExp(`from=${today()}`));
});

test('from a request of another application every link leads to what there is of it', async ({ page }) => {
  const owner = await newOwner(page, 'Links Elsewhere Co');
  const { id: second } = await owner.call<{ id: string }>('POST', `/v1/orgs/${owner.org}/apps`, { name: 'Storefront' });
  const key = await newKey(owner, 'shop key', { 'x-litegen-app-id': second });
  const id = await spend(page, key.key, 'images', { 'x-litegen-end-user': 'zoe' });
  await spend(page, key.key, 'images', { 'x-litegen-end-user': 'zoe' });
  await page.goto(`/spend?log=${id}`);
  const summary = page.getByTestId('trace-summary');
  await expect(summary).toContainText('Storefront');
  await expect(summary.getByRole('link', { name: 'shop key' }), 'the page API keys has the application’s that one acts in').toHaveCount(0);
  await expect(page.getByTestId('trace-key-requests'), 'nor has its log').toHaveCount(0);
  for (const [whose, narrowed] of [['key', `key_id=${key.id}`], ['end-user', 'end_user=zoe']]) {
    await page.goto(`/spend?log=${id}`);
    await page.getByTestId(`trace-${whose}-spend`).click();
    await expect(page).toHaveURL(new RegExp(`/spend\\?${narrowed}$`));
    await expect(charges(page), whose).toHaveCount(2);
  }
  // The end users are the whole organization's as well.
  await page.goto('/end-users');
  await page.getByTestId('end-user-spend-zoe').click();
  await expect(charges(page)).toHaveCount(2);
});
