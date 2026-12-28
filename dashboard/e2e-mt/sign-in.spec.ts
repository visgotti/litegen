import { test, expect, type Page } from '@playwright/test';
import { DASHBOARD, MASTER_KEY, PW, actsIn, answers, asks, hold, newMember, newOwner } from './support';

// Signing in and out (playwright.multitenant.config.ts): with an account, with
// an API key, what a refusal says, and what signing out leaves behind.

const stored = (page: Page) => page.evaluate(() => Object.keys(localStorage).sort());

async function signIn(page: Page, email: string, password = PW) {
  await page.getByTestId('login-email').fill(email);
  await page.getByTestId('login-password').fill(password);
  await page.getByTestId('login-submit').click();
}

test('a wrong current password is said on the form and keeps the sign-in', async ({ page }) => {
  await newOwner(page, 'Typo Co');
  await page.goto('/account');
  const change = async (current: string) => {
    await page.getByTestId('account-current-password').fill(current);
    await page.getByTestId('account-password').fill('a-brand-new-password-456');
    await page.getByTestId('account-confirm-password').fill('a-brand-new-password-456');
    await page.getByTestId('account-change-password-submit').click();
  };
  await change('not-my-password-123');
  await expect(page.getByTestId('account-password-error')).toContainText('incorrect');
  await expect(page).toHaveURL(/\/account$/);
  await change(PW);
  await expect(page.getByText('Password changed')).toBeVisible();
});

test("a hook's 401 on a quote signs nobody out; a refused session does", async ({ page, browser }) => {
  const owner = await newOwner(page, 'Hook Co');
  await page.route(u => u.pathname === '/v1/images/cost', route => route.fulfill({
    status: 401,
    json: { error: { message: 'sign in first', type: 'hook_refused', code: 'refused_by_hook' } },
  }));
  await page.goto('/playground');
  const quoted = page.waitForResponse(r => new URL(r.url()).pathname === '/v1/images/cost');
  await page.getByTestId('playground-prompt').fill('a lamp');
  await quoted;
  await page.waitForTimeout(300);
  await expect(page).toHaveURL(/\/playground$/);

  // The session itself ended (another browser changed the password): back to sign-in, and here afterwards.
  const elsewhere = await browser.newContext({ baseURL: DASHBOARD });
  const other = await elsewhere.newPage();
  await other.request.post(`${DASHBOARD}/v1/auth/login`, { data: { email: owner.email, password: PW } });
  const csrf = ((await (await other.request.get(`${DASHBOARD}/v1/auth/csrf`)).json()) as { csrf_token: string }).csrf_token;
  const changed = await other.request.patch(`${DASHBOARD}/v1/account`, { headers: { 'x-csrf-token': csrf }, data: { current_password: PW, new_password: 'changed-elsewhere-789' } });
  expect(changed.ok(), await changed.text()).toBe(true);
  await elsewhere.close();
  await page.getByRole('link', { name: 'Generations' }).click();
  await expect(page).toHaveURL(/\/login\?next=%2Fgenerations/);
});

test('signing out ends the session, forgets a saved API key and the Playground’s history', async ({ page }) => {
  await newOwner(page, 'Leave Co');
  await page.goto('/playground');
  await expect(page.getByTestId('playground-model')).toHaveValue(/mock/);
  await page.getByTestId('playground-prompt').fill('a private prompt');
  await page.getByTestId('playground-generate').click();
  await expect(page.getByTestId('playground-history-row-0')).toContainText('a private prompt');
  // A key saved in this browser earlier: it must not outlive the sign-out.
  await page.evaluate(k => localStorage.setItem('litegen_api_key', k), MASTER_KEY);
  await page.getByTestId('user-menu-toggle').click();
  await page.getByTestId('user-menu-signout').click();
  await expect(page).toHaveURL(/\/login$/);
  expect(await stored(page), 'nothing of theirs is left').not.toEqual(expect.arrayContaining([expect.stringMatching(/api_key|playground|active_/)]));
  expect((await page.request.get('/v1/auth/me')).status(), 'the session is over on the server').toBe(401);
  await page.goto('/');
  await expect(page).toHaveURL(/\/login/);
});

test('signing out during a Compare run leaves nothing of it in the browser', async ({ page }) => {
  await newOwner(page, 'Leaving Co');
  await page.goto('/playground');
  await page.getByTestId('pg-mode-compare').click();
  await page.getByTestId('pg-model-mock/image-gen').locator('input').check();
  await page.getByTestId('pg-prompt').fill('a private idea');
  const release = await hold(page, /^\/v1\/images\/generations$/, 'POST');
  await page.getByTestId('pg-generate').click();
  await expect(page.getByTestId('pg-cancel')).toBeVisible();
  await page.getByTestId('user-menu-toggle').click();
  await page.getByTestId('user-menu-signout').click();
  await expect(page).toHaveURL(/\/login$/);
  release();
  await page.waitForTimeout(300); // the run has ended, wherever it ends
  expect(await page.evaluate(() => Object.keys(localStorage).filter(k => k.includes('playground')))).toEqual([]);
});

test('a run that ends while the server is told of the sign-out leaves nothing in the browser either', async ({ page }) => {
  await newOwner(page, 'Parting Co');
  await page.goto('/playground');
  await page.getByTestId('playground-prompt').fill('a private idea');
  const answer = await hold(page, /^\/v1\/images\/generations$/, 'POST');
  const goodbye = await hold(page, /^\/v1\/auth\/logout$/, 'POST');
  await page.getByTestId('playground-generate').click();
  await expect(page.getByTestId('playground-cancel')).toBeVisible();
  await page.getByTestId('user-menu-toggle').click();
  await page.getByTestId('user-menu-signout').click();
  answer();
  await expect(page.getByTestId('playground-history-row-0')).toContainText('a private idea');
  goodbye();
  await expect(page).toHaveURL(/\/login$/);
  await expect.poll(() => page.evaluate(() => Object.keys(localStorage).filter(k => k.includes('playground')))).toEqual([]);
});

test('a tab still asking who is signed in takes the sign-in another tab has just made', async ({ page }) => {
  // The first page asks who is signed in; the key arrives before the answer does.
  let answer = () => {};
  const held = new Promise<void>(resolve => { answer = resolve; });
  await page.route(u => u.pathname === '/v1/auth/me', async route => {
    const response = await route.fetch();
    await held;
    await route.fulfill({ response });
  });
  await page.goto('/');
  await page.evaluate(k => localStorage.setItem('litegen_api_key', k), MASTER_KEY);
  answer();
  await expect(page.getByTestId('auth-status')).toContainText('master key');
  expect(await stored(page), 'the old session’s end takes no key with it').toContain('litegen_api_key');
});

test('a sign-out the server never heard is said, not shown as done', async ({ page }) => {
  await newOwner(page, 'Offline Co');
  await page.goto('/');
  await page.route(u => u.pathname === '/v1/auth/logout', route => route.abort());
  await page.getByTestId('user-menu-toggle').click();
  await page.getByTestId('user-menu-signout').click();
  await expect(page.getByTestId('signout-error')).toContainText('still signed in');
  await expect(page).not.toHaveURL(/\/login/);
  await page.unroute(u => u.pathname === '/v1/auth/logout');
});

test("one account's Playground history is not the next one's, on the same browser", async ({ page, browser }) => {
  const owner = await newOwner(page, 'Shared PC');
  const member = await newMember(browser, owner, 'member');
  await member.close();
  await page.goto('/playground');
  await page.getByTestId('playground-prompt').fill('the owner’s idea');
  await page.getByTestId('playground-generate').click();
  await expect(page.getByTestId('playground-history-row-0')).toBeVisible();
  // Their session ends without a sign-out; the member signs in here next.
  await page.context().clearCookies();
  await page.goto('/login');
  await signIn(page, member.email);
  await expect(page.getByTestId('user-menu-email')).toContainText(member.email);
  await page.getByRole('link', { name: 'Playground' }).click();
  await expect(page.getByTestId('playground-model')).toHaveValue(/mock/);
  await expect(page.getByTestId('playground-history-row-0')).toHaveCount(0);
});

test('signing up, a lockout and a refused social sign-in each say what happened', async ({ page }) => {
  const owner = await newOwner(page, 'Words Co');
  await page.context().clearCookies();
  await page.goto('/signup');
  await page.getByTestId('signup-email').fill(owner.email);
  await page.getByTestId('signup-password').fill(PW);
  await page.getByTestId('signup-confirm-password').fill(PW);
  await page.getByTestId('signup-submit').click();
  await expect(page.getByTestId('signup-error')).toContainText('already has an account');
  await expect(page.getByTestId('signup-error')).not.toContainText('closed');

  await page.goto('/login');
  for (let i = 0; i < 12; i++) {
    const r = await page.request.post('/v1/auth/login', { data: { email: owner.email, password: `wrong-${i}-password` } });
    if (r.status() === 429) break;
  }
  await signIn(page, owner.email);
  await expect(page.getByTestId('login-error')).toContainText(/Try again in (about )?\d+ (second|minute)/);
  await expect(page.getByTestId('login-error')).not.toContainText('locked_out');

  await page.goto('/login?error=account_not_invited&next=%2Fkeys');
  await expect(page.getByTestId('login-error')).toContainText('invit');
  await page.goto('/login?error=access_denied');
  await expect(page.getByTestId('login-error')).toContainText('cancelled');
  await page.goto('/login?error=something_new');
  await expect(page.getByTestId('login-error'), 'a code this page does not know still says it failed').toBeVisible();
});

test('an invitation that could not be read is not called invalid', async ({ page }) => {
  let down = true;
  await page.route(u => /^\/v1\/auth\/invitations\//.test(u.pathname), route => (down ? route.abort() : route.continue()));
  await page.goto('/invite/some-token');
  await expect(page.getByTestId('invite-load-error')).toBeVisible();
  await expect(page.getByText('Invitation not found')).toHaveCount(0);
  down = false;
  await page.getByTestId('invite-load-error-retry').click();
  await expect(page.getByText('Invitation not found')).toBeVisible();
});

test('an invitation opened by the one invited, signed in, takes one press', async ({ page, browser }) => {
  const host = await (await browser.newContext({ baseURL: DASHBOARD })).newPage();
  const inviter = await newOwner(host, 'Host Co');
  const guest = await newOwner(page, 'Guest Co');
  const { token } = await inviter.call<{ token: string }>('POST', `/v1/orgs/${inviter.org}/members`, { email: guest.email, role: 'member' });
  await page.goto(`/invite/${token}`);
  await expect(page.getByTestId('accept-org'), 'what they would join').toHaveText('Host Co');
  await expect(page.getByTestId('accept-from'), 'and who asks them to').toHaveText(inviter.email);
  await expect(page.getByTestId('accept-join')).toHaveText(`Join as ${guest.email}`);
  await expect(page.getByTestId('accept-password'), 'their sign-in is proof enough').toHaveCount(0);
  await page.getByTestId('accept-join').click();
  // They land in the organization they joined, with the role they were given, and keep their own.
  await expect(actsIn(page)).toHaveText(/Host Co/);
  await expect(page.getByTestId('user-menu-role')).toContainText(/member/i);
  await expect(page.getByTestId('org-switcher').locator('option')).toHaveCount(2);
  await host.context().close();
});

test('an invitation for somebody else says whose it is, and lets one sign out and join as them', async ({ page }) => {
  const owner = await newOwner(page, 'Shared Desk Co');
  const invited = `new+${Date.now()}@litegen.test`;
  const { token } = await owner.call<{ token: string }>('POST', `/v1/orgs/${owner.org}/members`, { email: invited, role: 'viewer' });
  await page.goto(`/invite/${token}`);
  await expect(page.getByTestId('accept-other-account')).toContainText(invited);
  await expect(page.getByTestId('accept-other-account')).toContainText(owner.email);
  await page.getByTestId('accept-signout').click();
  await expect(page.getByTestId('accept-how'), 'this gateway has neither GitHub nor Google').toHaveText('Set the password you will sign in with.');
  for (const field of ['accept-password', 'accept-confirm-password']) await page.getByTestId(field).fill(PW);
  await page.getByTestId('accept-submit').click();
  await expect(page.getByTestId('user-menu-email')).toHaveText(invited);
  await expect(actsIn(page)).toHaveText(/Shared Desk Co/);
});

test('someone with an account, sent back from GitHub, signs in and comes back to the invitation', async ({ page, browser }) => {
  const host = await (await browser.newContext({ baseURL: DASHBOARD })).newPage();
  const inviter = await newOwner(host, 'Return Co');
  const guest = await newOwner(page, 'Returning Co');
  const { token } = await inviter.call<{ token: string }>('POST', `/v1/orgs/${inviter.org}/members`, { email: guest.email, role: 'admin' });
  await guest.call('POST', '/v1/auth/logout');
  // Where the server sends a GitHub sign-in it does not know: an account has that address already.
  await page.goto(`/invite/${token}?invite_error=account_exists`);
  await expect(page.getByTestId('invite-error')).toContainText('An account here has this address');
  await page.getByTestId('accept-sign-in').click();
  await page.getByTestId('login-email').fill(guest.email);
  await page.getByTestId('login-password').fill(PW);
  await page.getByTestId('login-submit').click();
  await page.getByTestId('accept-join').click();
  await expect(actsIn(page)).toHaveText(/Return Co/);
  await host.context().close();
});

test('leaving for GitHub to sign in, sign up or accept an invitation forgets an API key kept in this browser', async ({ page }) => {
  // Their session is in this browser already; GitHub, which sends them back signed in, is played.
  const owner = await newOwner(page, 'Coming Back Co');
  const { token } = await owner.call<{ token: string }>('POST', `/v1/orgs/${owner.org}/members`, { email: `new+${Date.now()}@litegen.test`, role: 'viewer' });
  await withConnections(page, () => []);
  await page.route(u => u.pathname === '/v1/auth/oauth/github/start', route => route.fulfill({
    contentType: 'text/html', body: "<script>location.replace(new URLSearchParams(location.search).get('next'))</script>",
  }));
  for (const [path, button, back] of [['/login?next=%2Fkeys', 'oauth-github', /\/keys$/], ['/signup', 'oauth-github', /\/$/], [`/invite/${token}`, 'accept-oauth-github', /\/$/]] as const) {
    await page.goto('/login');
    await page.evaluate(k => localStorage.setItem('litegen_api_key', k), MASTER_KEY);
    await page.goto(path);
    await page.getByTestId(button).click();
    await expect(page, path).toHaveURL(back);
    await expect(page.getByTestId('user-menu-email'), `${path}: the account, not the key`).toHaveText(owner.email);
    expect(await stored(page), path).not.toContain('litegen_api_key');
  }
});

test('after signing in over a live session, the first change works', async ({ page, browser }) => {
  const owner = await newOwner(page, 'Swap Co');
  const admin = await newMember(browser, owner, 'admin');
  await admin.close();
  await page.goto('/organization');
  // A change first, so the page holds the owner's CSRF token.
  await page.getByTestId('org-name-input').fill('Swap Co 2');
  await page.getByTestId('org-name-save').click();
  await expect(page.getByTestId('org-switcher')).toContainText('Swap Co 2');
  await page.evaluate(() => { history.pushState({}, '', '/login'); dispatchEvent(new PopStateEvent('popstate')); });
  await signIn(page, admin.email);
  await expect(page.getByTestId('user-menu-email')).toContainText(admin.email);
  await page.getByRole('link', { name: 'Organization' }).click();
  await page.getByTestId('org-name-input').fill('Swap Co 3');
  await page.getByTestId('org-name-save').click();
  await expect(page.getByTestId('org-switcher')).toContainText('Swap Co 3');
});

test('an API key is offered the pages it may open, starts on one, and is named', async ({ page, browser }) => {
  const owner = await newOwner(page, 'Key Login Co');
  const kinds = [
    { name: 'Web app', scopes: 'generate', start: /\/playground$/, pages: ['Playground', 'Generations', 'Models', 'Connect', 'Health'] },
    { name: 'Reports', scopes: 'read', start: /\/$/, pages: ['Overview', 'Generations', 'Models', 'Connect', 'Logs', 'Spend', 'Health', 'Budgets', 'End users'] },
    { name: 'Manages', scopes: 'admin', start: /\/$/, pages: ['Overview', 'Connect', 'Logs', 'Spend', 'Health', 'Audit', 'API keys', 'Budgets', 'End users'] },
    { name: 'Ops', scopes: 'generate,read,admin', start: /\/$/, pages: ['Overview', 'Playground', 'Generations', 'Models', 'Connect', 'Logs', 'Spend', 'Health', 'Audit', 'API keys', 'Budgets', 'End users'] },
  ];
  for (const { name, scopes, start, pages } of kinds) {
    const { key } = await owner.call<{ key: string }>('POST', '/v1/keys', { name, scopes });
    const context = await browser.newContext({ baseURL: DASHBOARD });
    const p = await context.newPage();
    const answered = answers(p);
    await p.goto('/login');
    await p.getByTestId('login-use-key').click();
    await p.getByTestId('login-key').fill(key);
    await p.getByTestId('login-key-submit').click();
    await expect(p, name).toHaveURL(start);
    await expect(p.getByTestId('auth-status')).toContainText(`API key “${name}”`);
    await expect(p.locator('.nav-list a'), name).toHaveText(pages);
    for (const link of await p.locator('.nav-list a').all()) {
      await link.click();
      await expect(p.locator('.page-title').first()).toBeVisible();
      await answered();
      await expect(p.locator('.notice-bad'), `${name}: ${await link.innerText()}`).toHaveCount(0);
    }
    if (scopes === 'generate') {
      await p.goto('/logs');
      await expect(p.getByTestId('forbidden-403')).toContainText('generate');
    }
    await context.close();
  }
});

test('nothing on a sign-in page goes away again: it waits for what the gateway offers', async ({ page }) => {
  const release = await hold(page, /^\/v1\/auth\/config$/);
  await page.goto('/login');
  await expect(page.getByTestId('auth-page')).toBeVisible();
  await page.waitForTimeout(300);
  await expect(page.locator('[data-testid^="oauth-"]'), 'this gateway has neither GitHub nor Google').toHaveCount(0);
  await expect(page.getByTestId('login-email')).toHaveCount(0);
  release();
  await expect(page.getByTestId('login-email')).toBeVisible();
  await expect(page.locator('[data-testid^="oauth-"]')).toHaveCount(0);
  await expect(page.getByTestId('login-signup-link'), 'anybody may sign up on a hosted gateway').toBeVisible();

  // One that can't say offers what it may have: the server refuses what it has not.
  await page.unrouteAll({ behavior: 'wait' });
  await page.route(u => u.pathname === '/v1/auth/config', route => route.fulfill({ status: 500, json: { error: { message: 'the database is away', type: 'internal_error' } } }));
  await page.reload();
  await expect(page.getByTestId('login-email')).toBeVisible();
  await expect(page.getByTestId('login-signup-link')).toBeVisible();
});

test('a gateway that does not answer is not a sign-out', async ({ page }) => {
  const owner = await newOwner(page, 'Down Co');
  let down = true;
  await page.route(u => u.pathname === '/v1/auth/me', route => (down ? route.fulfill({ status: 502, body: 'bad gateway' }) : route.continue()));
  await page.goto('/keys');
  await expect(page.getByTestId('auth-unreachable')).toBeVisible();
  await expect(page).toHaveURL(/\/keys$/);
  down = false;
  await page.getByTestId('auth-unreachable-retry').click();
  await expect(page.getByTestId('user-menu-email')).toContainText(owner.email);
  await expect(page.locator('.page-title')).toHaveText('API keys');
});

test('active sessions can be told apart, and the role shown is the one held here', async ({ page, browser }) => {
  const owner = await newOwner(page, 'Sessions Co');
  const other = await browser.newContext({ baseURL: DASHBOARD, userAgent: 'Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0' });
  const signedIn = await other.request.post(`${DASHBOARD}/v1/auth/login`, { data: { email: owner.email, password: PW } });
  expect(signedIn.ok()).toBe(true);
  await page.goto('/account');
  const rows = page.locator('[data-testid^="account-session-row-"]');
  await expect(rows).toHaveCount(2);
  await expect(page.getByTestId('account-session-current')).toHaveCount(1);
  await expect(rows.filter({ hasText: 'Firefox' })).toHaveCount(1);
  await expect(rows.filter({ has: page.getByTestId('account-session-current') }).getByRole('button'), 'this browser signs out from the menu').toHaveCount(0);
  await expect(page.getByTestId('account-role')).toContainText('owner');
  await expect(page.getByTestId('account-role')).toContainText('Sessions Co');
  await rows.filter({ hasText: 'Firefox' }).getByRole('button', { name: 'Sign out' }).click();
  await expect(rows).toHaveCount(1);
  expect((await other.request.get(`${DASHBOARD}/v1/auth/me`)).status()).toBe(401);
  await other.close();
});

test('one press signs out everywhere else, and leaves this browser signed in', async ({ page, browser }) => {
  const owner = await newOwner(page, 'Elsewhere Co');
  const others = await Promise.all([1, 2, 3].map(() => browser.newContext({ baseURL: DASHBOARD })));
  for (const other of others) expect((await other.request.post('/v1/auth/login', { data: { email: owner.email, password: PW } })).ok()).toBe(true);
  await page.goto('/account');
  const rows = page.locator('[data-testid^="account-session-row-"]');
  await expect(rows).toHaveCount(4);
  // One of them has ended since the page was read.
  await signOutOf(others[0]);
  await page.getByTestId('account-sign-out-others').click();
  await expect(rows).toHaveCount(1);
  await expect(page.getByTestId('account-session-error')).toHaveCount(0);
  await expect(page.getByTestId('account-session-current')).toBeVisible();
  await expect(page.getByTestId('account-sign-out-others'), 'there is nobody else').toHaveCount(0);
  for (const other of others) {
    expect((await other.request.get('/v1/auth/me')).status()).toBe(401);
    await other.close();
  }
  await page.reload();
  await expect(page.getByTestId('user-menu-email')).toHaveText(owner.email);
});

/** Signs out the session `context` holds. */
async function signOutOf(context: import('@playwright/test').BrowserContext) {
  const { csrf_token } = (await (await context.request.get('/v1/auth/csrf')).json()) as { csrf_token: string };
  expect((await context.request.post('/v1/auth/logout', { headers: { 'x-csrf-token': csrf_token } })).ok()).toBe(true);
}

test('a mistyped address is put right on Account, with the password', async ({ page }) => {
  const owner = await newOwner(page, 'Typo Address Co');
  const right = `right+${Date.now()}@litegen.test`;
  await page.goto('/account');
  await page.getByTestId('account-email-change').click();
  await page.getByTestId('account-new-email').fill(right);
  await page.getByTestId('account-email-password').fill('not-my-password-123');
  await page.getByTestId('account-email-save').click();
  await expect(page.getByTestId('account-email-error')).toContainText('incorrect');
  await expect(page.getByTestId('user-menu-email')).toHaveText(owner.email);
  await page.getByTestId('account-email-password').fill(PW);
  await page.getByTestId('account-email-save').click();
  await expect(page.getByTestId('account-email')).toContainText(right);
  await expect(page.getByTestId('user-menu-email'), 'the bar says it too').toHaveText(right);
  await expect(page.getByTestId('account-new-email')).toHaveCount(0);
  await page.getByTestId('user-menu-toggle').click();
  await page.getByTestId('user-menu-signout').click();
  await signIn(page, right);
  await expect(page.getByTestId('user-menu-email')).toHaveText(right);
});

/** Account as it is for someone with these social sign-ins connected, on a gateway that has both. */
async function withConnections(page: Page, connected: () => string[]) {
  await page.route(u => u.pathname === '/v1/auth/config', async route => {
    const response = await route.fetch();
    await route.fulfill({ response, json: { ...(await response.json()), providers_enabled: ['github', 'google'] } });
  });
  await page.route(u => u.pathname === '/v1/account', async route => {
    if (route.request().method() !== 'GET') return route.continue();
    const response = await route.fetch();
    await route.fulfill({ response, json: { ...(await response.json()), has_password: true, connected_providers: connected() } });
  });
}

test('an account with a password can connect GitHub or Google from Account', async ({ page }) => {
  await newOwner(page, 'Connect Co');
  let connected = ['google'];
  await withConnections(page, () => connected);
  await page.goto('/account?connect_error=provider_in_use');
  await expect(page.getByTestId('account-connect-error')).toContainText('another account');
  await expect(page.getByTestId('account-connected-google')).toBeVisible();
  await page.route(u => u.pathname === '/v1/account/connections/github', route => {
    connected = ['google', 'github'];
    return route.fulfill({ json: { authorize_url: `${DASHBOARD}/account?connected=github` } });
  });
  const asked = page.waitForRequest(r => r.method() === 'POST' && new URL(r.url()).pathname === '/v1/account/connections/github');
  await page.getByTestId('account-connect-github').click();
  expect((await asked).headers()['x-csrf-token'], 'a change from a session').toBeTruthy();
  await expect(page).toHaveURL(/connected=github/);
  await expect(page.getByTestId('account-connected-notice')).toContainText('GitHub');
});

test('GitHub or Google can be taken off an account, unless it is the only way in', async ({ page }) => {
  await newOwner(page, 'Disconnect Co');
  let connected = ['github', 'google'];
  await withConnections(page, () => connected);
  await page.route(u => u.pathname.startsWith('/v1/account/connections/'), route => {
    if (connected.length === 1) {
      return route.fulfill({ status: 409, json: { error: { type: 'conflict', code: 'last_sign_in_method', message: 'this is the only way the account can sign in' } } });
    }
    connected = connected.filter(p => !route.request().url().endsWith(p));
    return route.fulfill({ status: 204 });
  });
  await page.goto('/account?connected=github');
  await expect(page.getByTestId('account-connected-notice')).toContainText('GitHub');
  await asks(page, page.getByTestId('account-disconnect-github'), ['GitHub', 'other sign-ins'], 'DELETE', /\/connections\/github$/);
  await expect(page.getByTestId('account-connected-github')).toHaveCount(0);
  await expect(page.getByTestId('account-connected-notice'), 'it is not connected any more').toHaveCount(0);
  await expect(page.getByTestId('account-connect-github')).toBeVisible();

  await page.getByTestId('account-disconnect-google').click();
  await page.getByTestId('confirm-ok').click();
  await expect(page.getByTestId('account-connect-error')).toContainText('only way');
  await expect(page.getByTestId('account-connect-error'), 'what to do first').toContainText('Connect GitHub first');
  await expect(page.getByTestId('account-connected-google')).toBeVisible();
  await page.unrouteAll({ behavior: 'wait' });
});
