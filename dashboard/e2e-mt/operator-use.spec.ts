import { test, expect } from '@playwright/test';
import { MASTER_KEY, brokenImage, dialog, newOwner, rand, withApiKey } from './support';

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
  await expect(row.getByRole('link', { name: '1 request' })).toHaveAttribute('href', `/logs?org_id=${owner.org}`);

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
