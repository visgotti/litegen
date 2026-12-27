import { test, expect } from '@playwright/test';
import { newOwner } from './support';

// Budgets and End users (playwright.multitenant.config.ts): whom each limit
// holds, by name, the way from a row to its form, and what a key is held to by
// itself.

test('limits are listed by name, and a row opens the form of whom it holds', async ({ page }) => {
  // Where the form has its fields on two lines, and is higher than what stands there while it loads.
  await page.setViewportSize({ width: 1024, height: 720 });
  const owner = await newOwner(page, 'Named Limits Co');
  const me = await owner.call<{ user: { id: string } }>('GET', '/v1/auth/me');
  const [first, key] = [await owner.call<{ id: string }>('POST', '/v1/keys', { name: 'Other key', scopes: 'generate' }), await owner.call<{ id: string }>('POST', '/v1/keys', { name: 'iOS app', scopes: 'generate' })];
  await owner.call('POST', '/v1/keys', { name: 'newest', scopes: 'generate' });
  await owner.call('PUT', `/v1/orgs/${owner.org}/limits`, { max_budget_usd: 1000 });
  await owner.call('PUT', `/v1/orgs/${owner.org}/members/${me.user.id}/limits`, { max_budget_usd: 90 });
  await owner.call('PUT', `/v1/keys/${key.id}/limits`, { max_budget_usd: 7 });
  await owner.call('POST', '/v1/end-users', { id: 'cust_1', alias: 'Jane & Co', limits: { max_budget_usd: 3 } });
  await page.goto('/budgets');
  await expect(page.getByTestId('limits-row-org')).toContainText('Named Limits Co');
  await expect(page.getByTestId('limits-row-org')).toContainText('$1,000.00');
  await expect(page.getByTestId('limits-row-member')).toContainText(owner.email);
  await expect(page.getByTestId('limits-row-key')).toContainText('iOS app');
  await expect(page.getByTestId('limits-row-end_user')).toContainText('Jane & Co');

  await page.getByTestId('limits-row-key').click();
  await expect(page).toHaveURL(new RegExp(`key=${key.id}`));
  await expect(page.getByTestId('key-select')).toHaveValue(key.id);
  await expect(page.getByTestId('key-limits-max')).toHaveValue('7');
  await expect(page.getByTestId('key-limits-save'), 'the whole form').toBeInViewport({ ratio: 1 });
  await page.getByTestId('key-select').selectOption(first.id);
  await expect(page.getByTestId('key-limits-max')).toHaveValue('');

  await page.getByTestId('limits-row-end_user').click();
  await expect(page).toHaveURL(/\/end-users\?id=cust_1$/);
  await expect(page.locator('[data-testid^="end-user-row-"]')).toHaveCount(1);
});

test('the key whose form comes first is one in use, not one that was revoked', async ({ page }) => {
  const owner = await newOwner(page, 'Revoked Last Co');
  const inUse = await owner.call<{ id: string }>('POST', '/v1/keys', { name: 'in use', scopes: 'generate' });
  await page.waitForTimeout(1100); // the server lists the newest first, by the second
  const gone = await owner.call<{ id: string }>('POST', '/v1/keys', { name: 'a leaked one', scopes: 'generate' });
  await owner.call('DELETE', `/v1/keys/${gone.id}`);
  await page.goto('/budgets');
  await expect(page.getByTestId('key-select')).toHaveValue(inUse.id);
  await expect(page.getByTestId('key-limits')).toContainText('in use');
});

test('what a key is held to by itself is said beside its budget: no page calls it unlimited', async ({ page }) => {
  const owner = await newOwner(page, 'Own Quota Co');
  const key = await owner.call<{ id: string }>('POST', '/v1/keys', { name: 'Mobile app', scopes: 'generate', token_quota: 25, rpm_limit: 600 });
  await page.goto('/budgets');
  await expect(page.getByTestId('limits-overview')).toContainText('1 API key has a quota or a rate of its own');
  await page.goto(`/budgets?key=${key.id}`);
  const own = page.getByTestId('key-own-limits');
  await expect(own).toContainText('$0.00 of its $25.00 quota spent, 600 requests a minute');
  await own.getByRole('link').click();
  await expect(page).toHaveURL(new RegExp(`/keys\\?key=${key.id}`));

  await owner.call('PUT', `/v1/keys/${key.id}/limits`, { max_budget_usd: 7 });
  await page.goto('/budgets');
  await expect(page.getByTestId('limits-row-key')).toContainText('$0.00 of its $25.00 quota spent, 600 requests a minute');
});

test('an end user is found by a link, and leads to their requests and what they spent', async ({ page }) => {
  const owner = await newOwner(page, 'Linked Users Co');
  for (const id of ['cust/1', 'cust_2']) await owner.call('POST', '/v1/end-users', { id });
  await page.goto('/end-users?id=cust%2F1');
  await expect(page.getByTestId('end-user-find')).toHaveValue('cust/1');
  await expect(page.locator('[data-testid^="end-user-row-"]')).toHaveCount(1);
  await expect(page.getByTestId('end-user-requests-cust/1')).toHaveAttribute('href', '/logs?end_user=cust%2F1');
  await expect(page.getByTestId('end-user-spend-cust/1')).toHaveAttribute('href', '/spend?end_user=cust%2F1');
  await page.getByTestId('end-user-find').fill('');
  await page.getByTestId('end-user-find-go').click();
  await expect(page.locator('[data-testid^="end-user-row-"]')).toHaveCount(2);
  await expect(page).toHaveURL(/\/end-users$/);
});
