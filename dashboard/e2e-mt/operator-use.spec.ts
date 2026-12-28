import fs from 'node:fs';
import { test, expect } from '@playwright/test';
import { DASHBOARD, MASTER_KEY, brokenImage, dialog, newOwner, rand, withApiKey } from './support';

// What whoever runs a hosted gateway sees of its use, signed in with the master
// key (playwright.multitenant.config.ts): every organization's requests and
// what they cost, never what was asked for. Each test has an organization of
// its own, so these run beside the others.

test('the operator starts with what each organization uses, and goes on from there to its requests', async ({ page, browser }) => {
  const name = `Busy customer ${rand()}`;
  const owner = await newOwner(page, name);
  await owner.call('POST', '/v1/images/generations', { model: 'mock/expensive-image', prompt: 'a secret lighthouse' }, { 'x-litegen-end-user': 'jane' });
  const failed = await brokenImage(owner);

  const operator = await withApiKey(browser, MASTER_KEY);
  await operator.goto('/');
  await expect(operator).toHaveURL(/\/spend$/);
  await expect(operator.getByTestId('spend-group-by')).toHaveValue('org');
  const row = operator.getByTestId('spend-report-row').filter({ hasText: name });
  await expect(row).toContainText('$5.00');
  await expect(row, 'one of its two requests failed').toContainText('1 (50%)');

  await row.click();
  await expect(operator.getByTestId('spend-total')).toHaveText('$5.00');
  await expect(operator).toHaveURL(new RegExp(`org_id=${owner.org}`));
  await expect(operator.getByTestId('spend-filter-org_id').locator('option:checked')).toHaveText(name);

  // Why one failed: its row in the log, and none of what was asked for.
  await operator.getByTestId(`spend-log-row-${failed}`).click();
  const panel = operator.getByTestId('trace-panel');
  await expect(panel).toContainText('mock job failed');
  await expect(panel.getByTestId('trace-summary')).toContainText(name);
  await expect(panel.getByTestId('trace-closed')).toContainText('for the organization alone');
  await expect(panel).not.toContainText('job_fails');
  for (const link of await panel.getByRole('link').all()) await expect(link, 'to pages the operator has').toHaveAttribute('href', /^\/(logs|spend|models)\?/);
  await operator.context().close();
});

test('the operator reads the requests of every organization, or of one, and takes them along', async ({ page, browser }) => {
  const name = `Writes in ${rand()}`;
  const owner = await newOwner(page, name);
  await owner.call('POST', '/v1/images/generations', { model: 'mock/image-gen', prompt: 'a lighthouse' });
  const failed = await brokenImage(owner);

  const operator = await withApiKey(browser, MASTER_KEY);
  const refused: string[] = [];
  operator.on('response', r => { if (r.status() >= 400) refused.push(`${r.request().method()} ${r.url()} ${r.status()}`); });
  await operator.goto('/logs');
  const rows = operator.locator('[data-testid^="logs-row-"]');
  await expect(operator.getByRole('columnheader', { name: 'Organization' })).toBeVisible();
  await expect(operator.getByTestId('logs-export-csv'), 'a file is one organization’s').toHaveCount(0);

  await operator.getByTestId('logs-filter-org_id').selectOption({ label: name });
  await operator.getByTestId('logs-filter-apply').click();
  await expect(rows).toHaveCount(2);
  await expect(rows.first()).toContainText(name);
  await operator.getByTestId('logs-filter-status').selectOption('failed');
  await operator.getByTestId('logs-filter-apply').click();
  await expect(rows).toHaveCount(1);
  await expect(rows).toContainText('mock job failed');
  const file = operator.waitForEvent('download');
  await operator.getByTestId('logs-export-csv').click();
  expect((await file).suggestedFilename()).toMatch(/\.csv$/);

  // By the id that a customer writes in with, whosever it is.
  await operator.goto(`/logs?id=${failed}`);
  await expect(rows).toHaveCount(1);
  await expect(rows).toContainText(name);
  await operator.goto(`/logs?log=${failed}`);
  await expect(operator.getByTestId('trace-summary')).toContainText('mock job failed');
  expect(refused).toEqual([]);
  await operator.context().close();
});

test('organizations are listed with what they used lately, and one is suspended and let go on', async ({ page, browser }) => {
  const name = `Late payer ${rand()}`;
  const owner = await newOwner(page, name);
  await owner.call('POST', '/v1/images/generations', { model: 'mock/expensive-image', prompt: 'a lighthouse' });
  const suspended = async () => (await owner.call<{ orgs: Array<{ suspended: { reason: string | null } | null }> }>('GET', '/v1/auth/me')).orgs[0].suspended;

  const operator = await withApiKey(browser, MASTER_KEY);
  await operator.goto('/gateway?tab=organizations');
  const row = operator.getByTestId(`gateway-org-${owner.org}`);
  await expect(row).toContainText('$5.00');
  await expect(row).toContainText('1 request');
  await expect(row.getByRole('link', { name: '$5.00' })).toHaveAttribute('href', `/spend?org_id=${owner.org}&group=day`);
  // Spend opens on the same thirty days, whose requests these are.
  await expect(row.getByRole('link', { name: '1 request' })).toHaveAttribute('href', `/spend?org_id=${owner.org}&group=day`);

  await operator.getByTestId(`gateway-org-suspend-${owner.org}`).click();
  await expect(dialog(operator)).toContainText(name);
  await expect(dialog(operator), 'what it still can').toContainText('read');
  await operator.getByTestId('org-suspend-reason').fill('The invoice of November is open');
  await operator.getByTestId('confirm-ok').click();
  await expect(row.getByTestId('gateway-org-suspended')).toHaveText('suspended');
  await expect(row).toContainText('The invoice of November is open');
  expect((await suspended())?.reason).toBe('The invoice of November is open');

  // That is taken back by one press: nothing is lost by it.
  await operator.getByTestId(`gateway-org-resume-${owner.org}`).click();
  await expect(row.getByTestId('gateway-org-suspended')).toHaveCount(0);
  await expect.poll(suspended).toBeNull();
  await operator.context().close();
});

test('over every organization a row says whose it is, and opens in that one alone', async ({ page, browser }) => {
  // Two customers whose end user has one id: "42" is somebody else at each.
  const [first, second, id] = [`Twin A ${rand()}`, `Twin B ${rand()}`, `cust-${rand()}`];
  const elsewhere = await browser.newContext({ baseURL: DASHBOARD });
  const [a, b] = [await newOwner(page, first), await newOwner(await elsewhere.newPage(), second)];
  const dear = { model: 'mock/expensive-image', prompt: 'dear' };
  for (const owner of [a, b, b]) await owner.call('POST', '/v1/images/generations', dear, { 'x-litegen-end-user': id });

  const operator = await withApiKey(browser, MASTER_KEY);
  await operator.goto(`/spend?group=end_user&end_user=${id}`);
  const rows = operator.getByTestId('spend-report-row');
  await expect(rows).toHaveCount(2);
  await expect(rows.first()).toContainText(second);
  await expect(rows.first()).toContainText('$10.00');
  await expect(rows.last()).toContainText(first);
  const file = operator.waitForEvent('download');
  await operator.getByTestId('spend-export-csv').click();
  const lines = fs.readFileSync((await (await file).path())!, 'utf8').trim().split('\r\n');
  expect(lines).toEqual(['end_user,name,org_id,org_name,requests,failed_requests,cost_usd', `${id},,${b.org},${second},2,0,10`, `${id},,${a.org},${first},1,0,5`]);

  await rows.last().click();
  await expect(operator).toHaveURL(new RegExp(`org_id=${a.org}`));
  await expect(operator.getByTestId('spend-total')).toHaveText('$5.00');
  await expect(operator.getByTestId('spend-filter-org_id').locator('option:checked')).toHaveText(first);
  await elsewhere.close();
  await operator.context().close();
});

test('what an organization used in thirty days leads to those requests, the failed ones to theirs', async ({ page, browser }) => {
  const owner = await newOwner(page, `Figures ${rand()}`);
  await owner.call('POST', '/v1/images/generations', { model: 'mock/image-gen', prompt: 'a lighthouse' });
  const failed = await brokenImage(owner);
  const operator = await withApiKey(browser, MASTER_KEY);
  const rows = operator.locator('[data-testid^="spend-log-row-"]');
  const leads = async (name: string, count: number) => {
    await operator.goto(`/gateway?tab=organizations&q=${owner.org}`);
    await operator.getByTestId(`gateway-org-${owner.org}`).getByRole('link', { name, exact: true }).click();
    await expect(operator.getByTestId('spend-requests'), name).toHaveText(String(count));
    await expect(rows).toHaveCount(count);
    await expect(operator.getByTestId('spend-filter-from')).toHaveValue(new Date(Date.now() - 29 * 86_400_000).toISOString().slice(0, 10));
  };
  await leads('2 requests', 2);
  await leads('1 failed', 1);
  await expect(operator.getByTestId(`spend-log-row-${failed}`)).toBeVisible();
  await operator.context().close();
});

test('one organization of many is found by its name or its id, and where one is stands in the address', async ({ page, browser }) => {
  const word = rand();
  const [owner, elsewhere] = [await newOwner(page, `Blue ${word} Games`), await browser.newContext({ baseURL: DASHBOARD })];
  const other = await newOwner(await elsewhere.newPage(), `Green ${word} Door`);
  await other.call('POST', '/v1/images/generations', { model: 'mock/image-gen', prompt: 'a green door' });
  await elsewhere.close();
  const operator = await withApiKey(browser, MASTER_KEY);
  const rows = operator.locator('tr[data-testid^="gateway-org-"]');
  const find = async (text: string) => {
    await operator.getByTestId('gateway-orgs-filter-q').fill(text);
    await operator.getByTestId('gateway-orgs-filter-apply').click();
  };
  await operator.goto('/gateway?tab=organizations');
  await find(word.toUpperCase());
  await expect(rows).toHaveCount(2);
  await find(owner.org.slice(0, 13));
  await expect(rows).toHaveCount(1);
  await expect(rows).toContainText(`Blue ${word} Games`);
  await expect(operator, 'on the tab one was on').toHaveURL(/tab=organizations/);
  await operator.reload();
  await expect(rows).toHaveCount(1);
  await find(`no ${word}`);
  await expect(operator.getByTestId('gateway-orgs-empty')).toContainText('No organizations match');
  await operator.getByTestId('gateway-orgs-empty').getByRole('button').click();
  await expect(rows.nth(1)).toBeVisible();

  // Page after page, into one of them and back.
  await operator.route(u => u.pathname === '/v1/admin/orgs/limits', async route => {
    const url = new URL(route.request().url());
    const at = Number(url.searchParams.get('page') ?? 1);
    const response = await route.fetch({ url: `${url.origin}${url.pathname}?q=${other.org}` });
    await route.fulfill({ response, json: { ...((await response.json()) as object), page: at, per_page: 50, total: 201, total_pages: 5 } });
  });
  await operator.goto('/gateway?tab=organizations');
  for (const at of [2, 3]) {
    await operator.getByTestId('gateway-orgs-next').click();
    await expect(operator.getByTestId('gateway-orgs-info')).toContainText(`Page ${at} of 5`);
  }
  await operator.getByTestId(`gateway-org-${other.org}`).getByRole('link').first().click();
  await expect(operator).toHaveURL(/\/spend\?/);
  await operator.goBack();
  await expect(operator.getByTestId('gateway-orgs-info')).toContainText('Page 3 of 5');
  // An open one is a step of its own.
  await operator.getByTestId(`gateway-org-edit-${other.org}`).click();
  await expect(operator.getByTestId('gateway-org-panel')).toContainText(`Green ${word} Door`);
  await expect(operator).toHaveURL(new RegExp(`org=${other.org}`));
  await operator.goBack();
  await expect(operator.getByTestId('gateway-org-panel')).toHaveCount(0);
  await expect(operator.getByTestId('gateway-orgs-info')).toContainText('Page 3 of 5');
  await operator.context().close();
});
