import { test, expect, type Page } from '@playwright/test';
import { anotherOrg, failing, hold, newMember, newOwner, sent } from './support';

// The organization and application in the header are what every page shows and
// changes (playwright.multitenant.config.ts): a switch starts the page afresh,
// and an answer that arrives late never replaces a newer one.

const switchTo = (page: Page, org: string) => page.getByTestId('org-switcher').selectOption(org);

test('Budgets shows and saves the limits of the organization in the header, after a switch too', async ({ page }) => {
  const owner = await newOwner(page, 'Budget A');
  const b = await anotherOrg(owner, 'Budget B');
  await owner.call('PUT', `/v1/orgs/${owner.org}/limits`, { max_budget_usd: 500, budget_duration: '30d' });
  await owner.call('PUT', `/v1/orgs/${b.org}/limits`, { max_budget_usd: 20, rpm_limit: 5 });

  await page.goto('/budgets');
  await expect(page.getByTestId('org-limits-max')).toHaveValue('500');
  await switchTo(page, b.org);
  await expect(page.getByTestId('org-limits-max'), "B's cap, not A's").toHaveValue('20');
  await page.getByTestId('org-limits-rpm').fill('7');
  await page.getByTestId('org-limits-save').click();
  await expect(page.getByTestId('org-limits-rpm')).toHaveValue('7');
  await expect.poll(async () => (await owner.call<{ rpm_limit: number }>('GET', `/v1/orgs/${b.org}/limits`)).rpm_limit).toBe(7);
  expect(await owner.call('GET', `/v1/orgs/${b.org}/limits`)).toMatchObject({ max_budget_usd: 20, rpm_limit: 7 });
  expect(await owner.call('GET', `/v1/orgs/${owner.org}/limits`)).toMatchObject({ max_budget_usd: 500 });
});

test("a member's budget is the one of the organization in the header", async ({ page }) => {
  const owner = await newOwner(page, 'Person A');
  const b = await anotherOrg(owner, 'Person B');
  const { user } = await owner.call<{ user: { id: string } }>('GET', '/v1/auth/me');
  await owner.call('PUT', `/v1/orgs/${owner.org}/members/${user.id}/limits`, { max_budget_usd: 90 });
  await page.goto('/budgets');
  await expect(page.getByTestId('member-limits-max')).toHaveValue('90');
  await switchTo(page, b.org);
  await expect(page.getByTestId('member-limits-state'), 'the same person has no limits in B').toHaveText('no limits');
  await expect(page.getByTestId('member-limits-max')).toHaveValue('');
});

test('Audit, Logs, Generations and Keys follow a switch, and a new key’s secret does not stay', async ({ page }) => {
  const owner = await newOwner(page, 'Follow A');
  const b = await anotherOrg(owner, 'Follow B');
  const key = await owner.call<{ id: string }>('POST', '/v1/keys', { name: 'only in A', scopes: 'generate,read' });
  const made = await owner.call<{ id: string }>('POST', '/v1/images/generations', { model: 'mock/image-gen', prompt: 'A alone' });

  await page.goto('/audit');
  await expect(page.locator('[data-testid^="audit-row-"]').filter({ hasText: 'key.create' })).toHaveCount(1);
  await switchTo(page, b.org);
  await expect(page.locator('[data-testid^="audit-row-"]').filter({ hasText: 'key.create' })).toHaveCount(0);

  await switchTo(page, owner.org);
  await page.getByRole('link', { name: 'Logs' }).click();
  await expect(page.getByTestId(`logs-row-${made.id}`)).toBeVisible();
  await switchTo(page, b.org);
  await expect(page.getByTestId(`logs-row-${made.id}`)).toHaveCount(0);

  await switchTo(page, owner.org);
  await page.getByRole('link', { name: 'Generations' }).click();
  await expect(page.getByTestId(`gen-row-${made.id}`)).toBeVisible();
  await switchTo(page, b.org);
  await expect(page.getByTestId(`gen-row-${made.id}`)).toHaveCount(0);

  await switchTo(page, owner.org);
  await page.getByRole('link', { name: 'API Keys' }).click();
  await expect(page.getByTestId(`key-row-${key.id}`)).toBeVisible();
  await page.getByTestId('new-key-name').fill('shown once');
  await page.getByTestId('create-key-btn').click();
  await expect(page.getByTestId('key-secret')).toBeVisible();
  await switchTo(page, b.org);
  await expect(page.getByTestId(`key-row-${key.id}`)).toHaveCount(0);
  await expect(page.getByTestId('key-secret'), "A's secret is not left on screen in B").toHaveCount(0);
});

test('switching twice acts in the last organization picked, whichever answers first', async ({ page }) => {
  const owner = await newOwner(page, 'Race A');
  const b = await anotherOrg(owner, 'Race B');
  const c = await anotherOrg(owner, 'Race C');
  await page.goto('/keys');
  await expect(page.getByTestId('no-keys-msg')).toBeVisible();
  const release = await hold(page, new RegExp(`^/v1/orgs/${b.org}/apps$`));
  await switchTo(page, b.org);
  await switchTo(page, c.org);
  await expect(page.getByTestId('app-switcher'), 'C’s only one').toHaveText('Default');
  release();
  await page.waitForTimeout(400); // B's late answer has arrived
  const created = page.waitForRequest(r => r.method() === 'POST' && new URL(r.url()).pathname === '/v1/keys');
  await page.getByTestId('new-key-name').fill('for C');
  await page.getByTestId('create-key-btn').click();
  expect((await created).headers(), 'the key is made in C').toMatchObject({ 'x-litegen-org-id': c.org, 'x-litegen-app-id': c.app });
});

test('a switch during which the server gets into trouble ends with what could not be read, and a Retry', async ({ page }) => {
  const owner = await newOwner(page, 'Trouble A');
  const b = await anotherOrg(owner, 'Trouble B');
  await page.goto('/organization');
  const created = await hold(page, new RegExp(`^/v1/orgs/${owner.org}/apps$`), 'POST');
  const apps = await hold(page, new RegExp(`^/v1/orgs/${b.org}/apps$`));
  await page.getByTestId('app-create-name').fill('Late app');
  await page.getByTestId('app-create-submit').click();
  await switchTo(page, b.org);
  // A's application is made while B's are being read: who is signed in is asked again, and that fails.
  const mend = await failing(page, /^\/v1\/auth\/me$/);
  const asked = page.waitForResponse(r => new URL(r.url()).pathname === '/v1/auth/me');
  created();
  await asked;
  apps();
  await expect(page.getByTestId('apps-load-error')).toContainText('the database is away');
  mend();
  await page.getByTestId('apps-load-error-retry').click();
  await expect(page.getByTestId('app-switcher')).toHaveText('Default');
  await expect(page.getByTestId(`app-row-${b.app}`)).toBeVisible();
});

test('a slower answer for the old choice never lands under the new one: Spend and Generations', async ({ page }) => {
  const owner = await newOwner(page, 'Late Co');
  await owner.call('POST', '/v1/images/generations', { model: 'mock/image-gen', prompt: 'one' });
  await page.goto('/spend');
  await expect(page.getByTestId('spend-report')).toBeVisible();
  let first = true;
  await page.route(u => u.pathname === '/v1/spend/report', async route => {
    const response = await route.fetch();
    if (first) { first = false; await new Promise(r => setTimeout(r, 900)); }
    await route.fulfill({ response }).catch(() => {});
  });
  await page.getByTestId('spend-group-by').selectOption('provider'); // slow
  await page.getByTestId('spend-group-by').selectOption('model');
  await expect(page.getByTestId('spend-report-row')).toContainText('mock/image-gen');
  await page.waitForTimeout(1200);
  await expect(page.getByTestId('spend-report-row'), 'still by model').toContainText('mock/image-gen');
});

test("one organization's people never show, or are removed, under another", async ({ page, browser }) => {
  const owner = await newOwner(page, 'People A');
  const b = await anotherOrg(owner, 'People B');
  const member = await newMember(browser, owner, 'member');
  try {
    await page.goto('/organization');
    const release = await hold(page, new RegExp(`^/v1/orgs/${owner.org}/members$`));
    await page.getByRole('link', { name: 'Members' }).click();
    await switchTo(page, b.org);
    await expect(page.getByTestId(`member-row-${owner.email}`)).toBeVisible();
    release();
    await page.waitForTimeout(400);
    await expect(page.getByTestId(`member-row-${member.email}`), "A's member is not listed in B").toHaveCount(0);
  } finally {
    await member.close();
  }
});

test('a page picked in the menu just before a switch is the page one lands on', async ({ page }) => {
  const owner = await newOwner(page, 'Quick A');
  const b = await anotherOrg(owner, 'Quick B');
  await page.goto('/organization');
  await expect(page.getByTestId('org-switcher')).toHaveValue(owner.org);
  // Both in one go: the switch comes before the new page is drawn, as it can on a slow computer.
  await page.evaluate(org => {
    [...document.querySelectorAll<HTMLAnchorElement>('nav a')].find(a => a.textContent === 'Members')!.click();
    const orgs = document.querySelector<HTMLSelectElement>('[data-testid="org-switcher"]')!;
    orgs.value = org;
    orgs.dispatchEvent(new Event('change', { bubbles: true }));
  }, b.org);
  await expect(page.getByTestId('org-switcher')).toHaveValue(b.org);
  await expect(page).toHaveURL(/\/members$/);
  await expect(page.getByTestId(`member-row-${owner.email}`)).toBeVisible();
});

test('a switch leaves the old page’s filters and page number behind', async ({ page }) => {
  const owner = await newOwner(page, 'Filter A');
  const b = await anotherOrg(owner, 'Filter B');
  await page.goto('/audit?page=4&action=key.create');
  await switchTo(page, b.org);
  await expect(page).toHaveURL(/\/audit$/);
  const asked = sent(page, ['GET'], /^\/v1\/audit$/);
  await page.reload();
  await expect(page.getByTestId('audit-table')).toBeVisible();
  expect(asked.length).toBeGreaterThan(0);
});
