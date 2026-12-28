import { test, expect, type Page } from '@playwright/test';
import { chooseModel, dayText, failing, newMember, newOwner, openKey, refuse, type Owner } from './support';

// What a page does when a read or a save fails (playwright.multitenant.config.ts):
// it says so and offers a retry, keeps what it had, and never saves a form it
// could not fill.

test('limits that could not be read are not "no limits", and cannot be saved over', async ({ page }) => {
  const owner = await newOwner(page, 'Cap Co');
  await owner.call('PUT', `/v1/orgs/${owner.org}/limits`, { max_budget_usd: 500 });
  const mend = await failing(page, new RegExp(`^/v1/orgs/${owner.org}/limits$`));
  await page.goto('/budgets');
  await expect(page.getByTestId('org-limits-error')).toContainText('the database is away');
  await expect(page.getByTestId('org-limits-save')).toHaveCount(0);
  await expect(page.getByTestId('org-limits-state')).toHaveCount(0);
  mend();
  await page.getByTestId('org-limits-error-retry').click();
  await expect(page.getByTestId('org-limits-max')).toHaveValue('500');
});

test('a budget that is used up says since when', async ({ page }) => {
  const owner = await newOwner(page, 'Spent Co');
  await owner.call('PUT', `/v1/orgs/${owner.org}/limits`, { max_budget_usd: 5 });
  await owner.call('POST', '/v1/images/generations', { model: 'mock/expensive-image', prompt: 'gold' });
  const csrf = ((await (await page.request.get('/v1/auth/csrf')).json()) as { csrf_token: string }).csrf_token;
  const refused = await page.request.post('/v1/images/generations', { headers: { 'x-csrf-token': csrf }, data: { model: 'mock/expensive-image', prompt: 'more gold' } });
  expect(refused.ok(), 'the budget is spent').toBe(false);
  await page.goto('/budgets');
  await expect(page.getByTestId('org-limits-spent')).toContainText(`Max budget used up ${dayText(new Date())}`);
});

test("an app's storage and access that could not be read are said, and not saved over", async ({ page }) => {
  await newOwner(page, 'Bucket Co');
  const mendStorage = await failing(page, /\/storage$/);
  const mendAccess = await failing(page, /\/access$/);
  await page.goto('/organization');
  await expect(page.getByTestId('storage-error')).toContainText('the database is away');
  await expect(page.getByTestId('storage-save')).toHaveCount(0);
  await expect(page.getByTestId('access-error')).toContainText('the database is away');
  await expect(page.getByTestId('access-save')).toHaveCount(0);
  mendStorage();
  mendAccess();
  await page.getByTestId('storage-error-retry').click();
  await page.getByTestId('access-error-retry').click();
  await expect(page.getByTestId('storage-save')).toBeVisible();
  await expect(page.getByTestId('access-save')).toBeVisible();
});

test('half of a bucket’s key pair is sent, and refused in the server’s words', async ({ page }) => {
  await newOwner(page, 'Half Key Co');
  await page.goto('/organization');
  await page.getByTestId('storage-bucket').fill('half-bucket');
  await page.getByTestId('storage-endpoint').fill('https://s3.half-bucket.invalid');
  await page.getByTestId('storage-access-key-id').fill('AKIAHALF0001');
  await page.getByTestId('storage-secret').fill('first-secret');
  await page.getByTestId('storage-save').click();
  // The server looks the endpoint's name up first, which can take a while.
  await expect(page.getByTestId('storage-configured')).toContainText('half-bucket', { timeout: 15_000 });
  // Rotating only the secret, as "leave blank to keep" invites.
  await page.getByTestId('storage-secret').fill('second-secret');
  const saved = page.waitForResponse(r => r.request().method() === 'PUT' && /\/storage$/.test(new URL(r.url()).pathname));
  await page.getByTestId('storage-save').click();
  const answer = await saved;
  expect(answer.request().postDataJSON(), 'what was typed went out').toMatchObject({ secret_access_key: 'second-secret' });
  if (answer.status() >= 400) {
    const { error } = (await answer.json()) as { error: { message: string } };
    await expect(page.getByTestId('storage-error')).toContainText(error.message);
    await expect(page.getByTestId('storage-secret'), 'what was typed is still there').toHaveValue('second-secret');
  }
});

test('one failed poll leaves the list up, and the next answer clears the message', async ({ page }) => {
  const owner = await newOwner(page, 'Poll Co');
  const job = await owner.call<{ id: string }>('POST', '/v1/videos/generations', { model: 'mock/held-video', prompt: 'a tide' });
  await page.goto('/generations');
  await expect(page.getByTestId(`gen-status-${job.id}`)).toContainText(/pending|processing/);
  const mend = await failing(page, /^\/v1\/generations$/);
  await expect(page.getByTestId('gen-error')).toContainText('the database is away', { timeout: 10_000 });
  await expect(page.getByTestId(`gen-row-${job.id}`), 'the list stays').toBeVisible();
  mend();
  await expect(page.getByTestId('gen-error')).toHaveCount(0, { timeout: 10_000 });
  await owner.call('PATCH', `/v1/generations/${job.id}`, { status: 'cancelled' });
});

test('a failed export, or a failed refresh, keeps the page', async ({ page }) => {
  const owner = await newOwner(page, 'Export Co');
  const made = await owner.call<{ id: string }>('POST', '/v1/images/generations', { model: 'mock/image-gen', prompt: 'one' });
  await page.goto('/logs');
  await expect(page.getByTestId(`logs-row-${made.id}`)).toBeVisible();
  const mend = await failing(page, /^\/v1\/logs$/);
  await page.getByTestId('logs-export-csv').click();
  await expect(page.getByTestId('logs-export-error')).toContainText('the database is away');
  await expect(page.getByTestId(`logs-row-${made.id}`)).toBeVisible();
  mend();

  const mendStats = await failing(page, /^\/v1\/stats$/);
  await page.getByRole('link', { name: 'Overview' }).click();
  await expect(page.getByTestId('overview-error')).toContainText('the database is away');
  mendStats();
  await page.getByTestId('overview-error-retry').click();
  await expect(page.locator('.stat-card').first()).toBeVisible();
  await expect(page.getByTestId('overview-error')).toHaveCount(0);
});

test('a read that failed is not shown as "there is nothing"', async ({ page }) => {
  await newOwner(page, 'Empty Co');
  const cases: Array<[string, RegExp, string, string]> = [
    ['/members', /^\/v1\/orgs\/[^/]+\/members$/, 'people-error', 'No members found'],
    ['/members', /^\/v1\/orgs\/[^/]+\/invitations$/, 'invitations-error', 'No pending invitations'],
    ['/account', /^\/v1\/account\/sessions$/, 'account-sessions-error', 'No active sessions'],
    ['/providers', /^\/v1\/providers$/, 'providers-error', 'No providers'],
    ['/connect', /^\/v1\/oauth\/grants$/, 'connected-apps-error', 'No apps connected'],
    ['/models', /^\/v1\/models$/, 'models-error', 'Loading models'],
    ['/end-users', /^\/v1\/end-users$/, 'end-users-error', 'No end users yet'],
    ['/keys', /^\/v1\/keys$/, 'keys-error', 'No API keys created yet'],
  ];
  for (const [path, read, testid, emptyText] of cases) {
    const mend = await failing(page, read);
    await page.goto(path);
    await expect(page.getByTestId(testid), `${path} says its read failed`).toContainText('the database is away');
    await expect(page.getByText(emptyText), `${path} does not say "${emptyText}"`).toHaveCount(0);
    mend();
    await page.getByTestId(`${testid}-retry`).click();
    await expect(page.getByTestId(testid), `${path} recovers`).toHaveCount(0);
  }
});

test('an organization with no model to use says so, instead of loading for ever', async ({ page }) => {
  await newOwner(page, 'No Models Co');
  await page.route(u => u.pathname === '/v1/models', route => route.fulfill({ json: { data: [] } }));
  await page.goto('/models');
  await expect(page.getByTestId('models-empty')).toBeVisible();
  await expect(page.getByText('Loading models')).toHaveCount(0);
});

test('a network failure on a change is said', async ({ page }) => {
  await newOwner(page, 'Net Co');
  await page.goto('/organization');
  await expect(page.getByTestId('app-create-name')).toBeVisible();
  await page.route(u => /\/apps$/.test(u.pathname), route => (route.request().method() === 'POST' ? route.abort() : route.fallback()));
  await page.getByTestId('app-create-name').fill('lost app');
  await page.getByTestId('app-create-submit').click();
  await expect(page.getByTestId('apps-error')).toContainText('reach');
  await expect(page.getByTestId('app-create-name'), 'what was typed is still there').toHaveValue('lost app');
});

const scrolledTo = (page: Page) => page.evaluate(() => Math.round(window.scrollY));
/** Enough of them for a page longer than its window. */
const many = async (owner: Owner, path: string, one: (i: number) => object) => { for (let i = 0; i < 20; i++) await owner.call('POST', path, one(i)); };

test('what a press far down a page came to is brought into view: a refusal, a secret, a form', async ({ page }) => {
  const owner = await newOwner(page, 'Far Down Co');
  const oldest = await owner.call<{ id: string }>('POST', '/v1/videos/generations', { model: 'mock/held-video', prompt: 'a tide' });
  await many(owner, '/v1/images/generations', i => ({ model: 'mock/image-gen', prompt: `cup ${i}` }));
  await refuse(page, /^\/v1\/generations\/[^/]+$/, 'PATCH');
  await page.goto('/generations');
  await page.getByTestId(`gen-cancel-${oldest.id}`).click();
  await expect(page.getByTestId('gen-action-error')).toBeInViewport({ ratio: 1 });
  await owner.call('PATCH', `/v1/generations/${oldest.id}`, { status: 'cancelled' });

  await many(owner, '/v1/keys', i => ({ name: `key ${i}`, scopes: 'generate' }));
  await refuse(page, /^\/v1\/keys\/[^/]+\/block$/, 'POST');
  await page.goto('/keys');
  await page.locator('[data-testid^="key-open-"]').last().click();
  await page.locator('[data-testid^="key-block-"]').click();
  await expect(page.getByTestId('key-error')).toBeInViewport({ ratio: 1 });
  await page.locator('[data-testid^="key-rotate-"]').click();
  await page.getByTestId('confirm-ok').click();
  await expect(page.getByTestId('key-rotate-result-banner'), 'shown this once').toBeInViewport({ ratio: 1 });

  await many(owner, '/v1/end-users', i => ({ id: `cust_${i}` }));
  await page.goto('/end-users');
  await page.locator('[data-testid^="end-user-limits-cust"]').last().click();
  await expect(page.getByTestId('end-user-limits-save'), 'the whole form').toBeInViewport({ ratio: 1 });

  // Refused only because somebody else changed the same person: said with a Retry.
  await page.route(u => /^\/v1\/orgs\/[^/]+\/members$/.test(u.pathname), route => route.fulfill({
    json: Array.from({ length: 20 }, (_, i) => ({ user_id: `u${i}`, email: `person${i}@litegen.test`, role: 'viewer' })),
  }));
  await refuse(page, /^\/v1\/orgs\/[^/]+\/members\/u19$/, 'PATCH', 409, 'changed_meanwhile');
  await page.goto('/members');
  await page.getByTestId('member-edit-person19@litegen.test').click();
  await page.getByTestId('member-edit-role-person19@litegen.test').selectOption('member');
  await page.getByTestId('member-edit-save-person19@litegen.test').click();
  await expect(page.getByTestId('person-error-retry')).toBeInViewport({ ratio: 1 });
});

test('what could not be read for a press is brought into view: a list’s next page, what a model takes', async ({ page }) => {
  const owner = await newOwner(page, 'Next Page Co');
  /** `path` answers its first page, and fails on the next. */
  const onePage = (path: RegExp, row: (i: number) => object, n: number) => page.route(u => path.test(u.pathname), route => (
    new URL(route.request().url()).searchParams.get('page') === '1'
      ? route.fulfill({ json: { data: Array.from({ length: n }, (_, i) => row(i)), total: n + 1, page: 1, per_page: n, total_pages: 2 } })
      : route.fulfill({ status: 500, json: { error: { message: 'the database is away', type: 'internal_error' } } })));

  // More of the page below it: the budgets themselves, and the keys after this one.
  await onePage(/^\/v1\/limits$/, i => ({ entity_type: 'end_user', entity_id: `cust_${i}`, spend_usd: 0 }), 50);
  await page.goto('/budgets');
  await expect(page.getByTestId('org-limits-save')).toBeVisible();
  await page.getByTestId('limits-next').click();
  await expect(page.getByTestId('limits-error')).toBeInViewport({ ratio: 1 });

  const { id } = await owner.call<{ id: string }>('POST', '/v1/keys', { name: 'hooked', scopes: 'generate', webhook_url: 'https://1.1.1.1/hook' });
  await onePage(/\/webhook-deliveries$/, i => ({ id: `try_${i}`, attempt_number: i, status_code: 200, success: true, created_at: '2026-12-25T10:00:00Z' }), 20);
  await page.goto('/keys');
  await openKey(page, id);
  await page.getByTestId(`key-deliveries-${id}`).click();
  await page.getByTestId('deliveries-next').click();
  await expect(page.locator('[data-testid^="key-deliveries-error-"]').first()).toBeInViewport({ ratio: 1 });

  // A run opened from the history, at the foot of the form.
  await page.goto('/playground');
  await chooseModel(page, 'mock/image-gen');
  await page.getByTestId('playground-prompt').fill('a boat');
  await page.getByTestId('playground-generate').click();
  await expect(page.getByTestId('playground-history-row-0')).toBeVisible();
  await page.getByTestId('pg-mode-compare').click();
  await page.getByTestId('pg-model-mock/image-gen').locator('input').check();
  await page.getByTestId('pg-generate').click();
  await expect(page.getByTestId('pg-history-row-0')).toBeVisible();
  await page.evaluate(() => { // as many runs as each history keeps
    for (const name of Object.keys(localStorage).filter(n => n.startsWith('litegen_playground_'))) {
      const [run] = JSON.parse(localStorage.getItem(name)!) as object[];
      localStorage.setItem(name, JSON.stringify(Array.from({ length: 10 }, (_, i) => ({ ...run, id: String(i) }))));
    }
  });
  await failing(page, /^\/v1\/models\/mock(%2F|\/)image-gen$/);
  await page.goto('/playground');
  await page.getByTestId('playground-history-row-9').click();
  await expect(page.getByTestId('playground-schema-error')).toBeInViewport({ ratio: 1 });
  await page.getByTestId('pg-mode-compare').click();
  await page.getByTestId('pg-history-row-9').click();
  await expect(page.getByTestId('pg-schemas-error')).toBeInViewport({ ratio: 1 });
});

test('a banner that is in view already, or of a list that is read by itself, leaves the page where it is', async ({ page }) => {
  const owner = await newOwner(page, 'Still Page Co');
  // In the bar that stays at the foot of the window.
  await refuse(page, /^\/v1\/orgs\/[^/]+\/allowed-models$/, 'PUT');
  await page.goto('/providers');
  await page.getByTestId('pool-mode-select').check();
  await expect(page.getByTestId('pool-save')).toBeVisible();
  await page.evaluate(() => window.scrollTo(0, 300));
  await page.getByTestId('pool-save').click();
  await expect(page.getByTestId('pool-save-error')).toBeInViewport({ ratio: 1 });
  await page.waitForTimeout(300);
  expect(await scrolledTo(page)).toBe(300);

  // Above a list someone is reading, when one of its polls fails.
  await many(owner, '/v1/images/generations', i => ({ model: 'mock/image-gen', prompt: `cup ${i}` }));
  const job = await owner.call<{ id: string }>('POST', '/v1/videos/generations', { model: 'mock/held-video', prompt: 'a tide' });
  await page.goto('/generations');
  const last = page.locator('[data-testid^="gen-row-"]').last();
  await last.scrollIntoViewIfNeeded();
  await failing(page, /^\/v1\/generations$/);
  await expect(page.getByTestId('gen-error')).toBeVisible();
  await page.waitForTimeout(300);
  await expect(last).toBeInViewport({ ratio: 1 });
  await expect(page.getByTestId('gen-error')).not.toBeInViewport();
  await owner.call('PATCH', `/v1/generations/${job.id}`, { status: 'cancelled' });
});

test('a refusal is said once, where it happened, with no second copy in a corner', async ({ page, browser }) => {
  const owner = await newOwner(page, 'Once Co');
  const member = await newMember(browser, owner, 'member');
  try {
    await member.page.goto('/keys');
    await member.page.getByTestId('new-key-name').fill('too much');
    await member.page.getByTestId('new-key-scopes').fill('generate,admin');
    const refused = member.page.waitForResponse(r => r.request().method() === 'POST' && new URL(r.url()).pathname === '/v1/keys');
    await member.page.getByTestId('create-key-btn').click();
    const answer = await refused;
    expect(answer.status()).toBe(403);
    const { error } = (await answer.json()) as { error: { message: string } };
    await expect(member.page.getByTestId('new-key-error')).toContainText(error.message);
    // Counted at once: a toast goes by itself after a few seconds.
    expect(await member.page.getByText(error.message).count()).toBe(1);
    await expect(member.page.getByTestId('new-key-name'), 'what was typed is still there').toHaveValue('too much');
  } finally {
    await member.close();
  }
});
