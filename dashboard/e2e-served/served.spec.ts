import { test, expect, type APIRequestContext, type Locator, type Page } from '@playwright/test';
import { readFileSync } from 'node:fs';
import http from 'node:http';
import type { AddressInfo } from 'node:net';

const MASTER_KEY = 'served-master-key';
const PASSWORD = 'super-secret-password-123';

/** What the browser refused or a script threw: the page's own policy stopping something of its own shows here. */
function troubles(page: Page): string[] {
  const said: string[] = [];
  page.on('pageerror', e => said.push(String(e)));
  page.on('console', m => { if (/Content Security Policy|Refused to|MIME type|Failed to fetch dynamically/i.test(m.text())) said.push(m.text()); });
  return said;
}

const withTheKey = (page: Page) => page.addInitScript(key => localStorage.setItem('litegen_api_key', key), MASTER_KEY);

test('every page opens by its address, and within its own policy', async ({ page }) => {
  const said = troubles(page);
  await withTheKey(page);
  await page.goto('/');
  const links = page.locator('nav a');
  await expect(links.first()).toBeVisible();
  const paths = await links.evaluateAll(all => all.map(a => a.getAttribute('href')!));
  expect(paths.length).toBeGreaterThan(10);
  for (const path of paths) {
    // As a bookmark or a reload opens it: the API has none of these addresses.
    await page.goto(path);
    await expect(page.locator('.page-title').first(), path).toBeVisible();
    await page.waitForLoadState('networkidle');
  }
  // One from before the page moved.
  await page.goto('/status');
  await expect(page.getByTestId('health-liveness-badge')).toContainText('alive');
  await page.goto('/no-such-page');
  await expect(page.getByTestId('no-such-page')).toBeVisible();
  expect(said).toEqual([]);
});

/** A picture, a clip and a 3D model, made and finished: their ids. */
async function oneOfEach(request: APIRequestContext): Promise<string[]> {
  const headers = { authorization: `Bearer ${MASTER_KEY}` };
  const made: string[] = [];
  for (const [route, model] of [['images', 'mock/visual-image-gen'], ['videos', 'mock/visual-video-gen'], ['models3d', 'mock/mesh-3d']]) {
    const answer = await request.post(`/v1/${route}/generations`, { headers, data: { model, prompt: 'a lighthouse at dusk' } });
    expect(answer.ok(), await answer.text()).toBe(true);
    made.push(((await answer.json()) as { id: string }).id);
  }
  for (const id of made) {
    await expect.poll(async () => ((await (await request.get(`/v1/generations/${id}`, { headers })).json()) as { status: string }).status, { timeout: 60_000 }).toBe('completed');
  }
  return made;
}

/** Whether an image has come, all of it. */
const drawn = (image: Locator, message: string) => expect.poll(() => image.evaluate((img: HTMLImageElement) => img.complete && img.naturalWidth), { message }).toBeGreaterThan(100);

test('a picture, a clip and a 3D model show under the policy', async ({ page, request }) => {
  const said = troubles(page);
  await withTheKey(page);
  const made = await oneOfEach(request);
  await page.goto('/generations');
  for (const id of made) await page.getByTestId(`gen-row-${id}`).getByRole('button').first().click();
  // The mock's clip is an animated GIF, which an <img> plays.
  for (const id of made.slice(0, 2)) await drawn(page.getByTestId(`gen-detail-${id}`).locator('img').first(), id);
  await expect(page.locator('.opened canvas').first(), 'the 3D viewer draws').toBeVisible({ timeout: 30_000 });
  expect(said).toEqual([]);
});

test('opened at another address than the gateway names, the pages have its files all the same', async ({ page, request }) => {
  await withTheKey(page);
  // It names localhost. A page at another name of the same computer may not read what is there.
  await page.goto('http://127.0.0.1:5299/playground?model=mock/mesh-3d');
  await page.getByTestId('playground-prompt').fill('a cube');
  await page.getByTestId('playground-generate').click();
  await expect(page.getByTestId('playground-mesh-viewer')).toHaveAttribute('data-state', 'loaded', { timeout: 60_000 });

  // From another computer: localhost is that one there, and nothing is found at it.
  const [picture, clip, mesh] = await oneOfEach(request);
  await page.route(u => u.host === 'localhost:5299', route => route.abort());
  await page.goto('http://10.1.2.3:5299/generations');
  for (const id of [picture, clip, mesh]) await page.getByTestId(`gen-row-${id}`).getByRole('button').first().click();
  for (const id of [picture, clip]) await drawn(page.getByTestId(`gen-media-${id}`), id);
  await expect(page.getByTestId(`gen-media-${mesh}`)).toHaveAttribute('data-state', 'loaded', { timeout: 60_000 });
  const saving = page.waitForEvent('download');
  await page.getByTestId(`gen-media-${mesh}-asset-0-download`).click();
  const saved = await saving;
  expect(saved.suggestedFilename()).toBe('mesh.glb');
  expect(readFileSync(await saved.path()).subarray(0, 4).toString('latin1'), 'the mesh itself').toBe('glTF');
  // A link to open, or to hand on, is one that leads there from here too.
  const file = /^http:\/\/10\.1\.2\.3:5299\/v1\/models3d\/assets\/.+\.png$/;
  await expect(page.getByTestId(`gen-media-${picture}-open`)).toHaveAttribute('href', file);
  await page.getByTestId(`gen-media-${picture}-copy`).click();
  await page.getByTestId('gen-filter-end_user').click();
  await page.keyboard.press('ControlOrMeta+V');
  await expect(page.getByTestId('gen-filter-end_user')).toHaveValue(file);
  // And the API's own link, given as a reference: its small picture.
  const { result_url } = (await (await request.get(`/v1/generations/${picture}`, { headers: { authorization: `Bearer ${MASTER_KEY}` } })).json()) as { result_url: string };
  expect(result_url).toMatch(/^http:\/\/localhost:5299\//);
  await page.goto('http://10.1.2.3:5299/playground?model=mock/region-image');
  await page.getByTestId('pg-ref-init-url').fill(result_url);
  await page.getByTestId('pg-ref-init-add-url').click();
  await drawn(page.getByTestId('pg-ref-init-item-0').locator('img'), 'the reference');
});

test('a gateway nobody has an account on asks for the first one, its Owner’s, and that sign-in lasts over plain HTTP', async ({ page }) => {
  await page.goto('/');
  await expect(page.getByRole('heading', { name: 'Create the first account' })).toBeVisible();
  await expect(page.getByTestId('signup-org-name'), 'a gateway of one organization has it already').toHaveCount(0);
  await expect(page.getByTestId('login-use-key'), 'whoever runs it has a key').toBeVisible();
  await page.getByTestId('signup-email').fill('owner@example.com');
  await page.getByTestId('signup-password').fill(PASSWORD);
  await page.getByTestId('signup-confirm-password').fill(PASSWORD);
  await page.getByTestId('signup-submit').click();
  await expect(page.getByTestId('user-menu-email')).toHaveText('owner@example.com');
  await expect(page.getByTestId('user-menu-role')).toContainText(/owner/i);
  await page.reload();
  await expect(page.getByTestId('user-menu-email')).toHaveText('owner@example.com');
  const cookies = await page.context().cookies();
  expect(cookies.filter(c => c.name.startsWith('litegen_')).map(c => c.secure)).toEqual([false, false]);

  // From now on people come by invitation, and no page offers another way.
  await page.getByTestId('user-menu-toggle').click();
  await page.getByTestId('user-menu-signout').click();
  await expect(page.getByTestId('login-email')).toBeVisible();
  await expect(page.getByTestId('login-by-invitation')).toContainText('invitation');
  await expect(page.getByTestId('login-signup-link')).toHaveCount(0);
  await page.goto('/signup');
  await expect(page.getByTestId('signup-closed')).toContainText('invitation');
  await expect(page.getByTestId('signup-email')).toHaveCount(0);
});

test('over plain HTTP on a network the page says why the sign-in was gone', async ({ page }) => {
  await page.goto('http://10.1.2.3:5299/login');
  await page.getByTestId('login-email').fill('owner@example.com');
  await page.getByTestId('login-password').fill(PASSWORD);
  await page.getByTestId('login-submit').click();
  await expect(page.getByTestId('login-error')).toContainText('plain HTTP');
  await expect(page.getByTestId('login-error')).toContainText('LITEGEN__SERVER__PUBLIC_BASE_URL=http://10.1.2.3:5299');
});

test('whoever looks after the accounts puts another’s address right', async ({ page, request }) => {
  await withTheKey(page);
  const headers = { authorization: `Bearer ${MASTER_KEY}` };
  const { token } = (await (await request.post('/v1/users', { headers, data: { email: 'colleage@example.com', role: 'member' } })).json()) as { token: string };
  expect((await request.post(`/v1/auth/invitations/${token}/accept`, { data: { password: PASSWORD } })).ok()).toBe(true);
  await page.goto('/users');
  await page.getByTestId('user-edit-colleage@example.com').click();
  await page.getByTestId('user-edit-email-colleage@example.com').fill('owner@example.com');
  await page.getByTestId('user-edit-save-colleage@example.com').click();
  await expect(page.getByTestId('person-error'), 'somebody else’s').toContainText('already');
  await page.getByTestId('user-edit-email-colleage@example.com').fill('colleague@example.com');
  await page.getByTestId('user-edit-save-colleage@example.com').click();
  await expect(page.getByTestId('user-row-colleague@example.com')).toContainText(/member/i);
  expect((await request.post('/v1/auth/login', { data: { email: 'colleague@example.com', password: PASSWORD } })).ok(), 'with the password they had').toBe(true);
});

test('the test models are turned off and on with a press, for everybody', async ({ page, request }) => {
  await withTheKey(page);
  const make = async () => (await request.post('/v1/images/generations', { headers: { authorization: `Bearer ${MASTER_KEY}` }, data: { model: 'mock/image-gen', prompt: 'a door' } })).status();
  await page.goto('/gateway?tab=providers');
  await expect(page.getByTestId('gateway-provider-status-mock')).toHaveText('on');
  await page.getByTestId('gateway-provider-tests').click();
  await expect(page.getByTestId('gateway-provider-status-mock')).toHaveText('off');
  expect(await make()).toBeGreaterThanOrEqual(400);
  // As on a new gateway that nobody gave a key: the first request has nothing to run on, and the way to something is beside it.
  await page.goto('/connect');
  await expect(page.getByTestId('sample-no-model')).toContainText('its provider');
  await page.getByTestId('sample-tests-on').click();
  await expect(page.getByTestId('sample-no-model')).toHaveCount(0);
  await expect(page.getByTestId('sample-code')).toContainText('mock/visual-image-gen');
  expect(await make()).toBe(200);
  await page.goto('/gateway?tab=providers');
  await expect(page.getByTestId('gateway-provider-status-mock')).toHaveText('on');
});

test('a vendor’s key is shown to the vendor when it is saved, the gateway’s and an organization’s own', async ({ page }) => {
  // BFL, which has one call that costs nothing and takes the right key only.
  const asked: string[] = [];
  let credits = 12.5;
  const vendor = http.createServer((request, answer) => {
    asked.push(`${request.method} ${request.url}`);
    const right = request.headers['x-key'] === 'bfl-right-1212eeee';
    answer.writeHead(right ? 200 : 403, { 'content-type': 'application/json' }).end(JSON.stringify(right ? { credits } : { detail: 'Not authenticated' }));
  });
  await new Promise<void>(up => vendor.listen(0, '127.0.0.1', up));
  try {
    await page.goto('/login');
    await page.getByTestId('login-email').fill('owner@example.com');
    await page.getByTestId('login-password').fill(PASSWORD);
    await page.getByTestId('login-submit').click();
    await expect(page.getByTestId('user-menu-email')).toHaveText('owner@example.com');

    await page.goto('/gateway?tab=providers&open=bfl');
    await page.getByTestId('gateway-provider-key').fill('bfl-mistyped-3434abcd');
    await page.getByTestId('gateway-provider-base').fill(`http://127.0.0.1:${(vendor.address() as AddressInfo).port}`);
    await page.getByTestId('gateway-provider-save').click();
    const row = page.getByTestId('gateway-provider-bfl');
    await expect(page.getByTestId('gateway-provider-status-bfl')).toHaveText('key refused');
    await expect(row, 'in the vendor’s words').toContainText('Not authenticated');
    await page.getByTestId('gateway-provider-edit-bfl').click();
    await page.getByTestId('gateway-provider-key').fill('bfl-right-1212eeee');
    await page.getByTestId('gateway-provider-save').click();
    await expect(page.getByTestId('gateway-provider-status-bfl')).toHaveText('key accepted');
    // A good key is of no use once its account is empty.
    credits = 0;
    await page.getByTestId('gateway-provider-check-bfl').click();
    await expect(page.getByTestId('gateway-provider-status-bfl')).toHaveText('no credit');
    // Opened again, the page asks by itself.
    await page.reload();
    await expect(page.getByTestId('gateway-provider-status-bfl')).toHaveText('no credit');

    await page.goto('/providers?open=bfl');
    await page.getByTestId('provider-key-field-bfl-key-0').fill('bfl-ours-mistyped-5656');
    await page.getByTestId('provider-key-save-bfl').click();
    await expect(page.getByTestId('provider-verdict-bfl')).toContainText('Not authenticated');
    await expect(page.getByTestId('provider-status-bfl')).toHaveText('key refused');
    // Health tells of both, and Gateway of its own alone.
    await page.goto('/status');
    const pictures = page.getByRole('row').filter({ has: page.getByText('bfl', { exact: true }) }).filter({ has: page.getByText('image', { exact: true }) });
    await expect(pictures).toHaveCount(2);
    await expect(pictures.filter({ hasText: 'Saved under Providers' })).toContainText('key refused');
    await expect(pictures.filter({ hasNotText: 'Saved under Providers' })).toContainText('no credit');
    await page.goto('/gateway?tab=providers');
    await expect(page.getByTestId('gateway-provider-status-bfl')).toHaveText('no credit');
    expect(asked.filter(a => a !== 'GET /v1/credits'), 'nothing that could cost').toEqual([]);
  } finally {
    vendor.close();
    await page.request.delete('/v1/admin/providers/bfl', { headers: { authorization: `Bearer ${MASTER_KEY}` } });
  }
});

test('what is to be copied is copied from a page that came over plain HTTP, in a dialog too', async ({ page }) => {
  await withTheKey(page);
  await page.goto('http://10.1.2.3:5299/keys');
  expect(await page.evaluate(() => window.isSecureContext), 'the browser gives such a page no clipboard').toBe(false);
  await page.getByTestId('new-key-name').fill('my app');
  await page.getByTestId('create-key-btn').click();
  const secret = await page.getByTestId('key-secret').innerText();
  await page.getByTestId('key-secret-copy').click();
  await expect(page.getByTestId('toast-info')).toContainText('Copied the secret');
  await expect(page.getByTestId('key-secret-copy'), 'the keyboard stays where it was').toBeFocused();
  await page.getByTestId('new-key-name').click();
  await page.keyboard.press('ControlOrMeta+V');
  await expect(page.getByTestId('new-key-name')).toHaveValue(secret);

  await page.goto('http://10.1.2.3:5299/users');
  await page.getByTestId('users-invite-btn').click();
  await page.getByTestId('invite-email').fill('colleague@example.com');
  await page.getByTestId('invite-send').click();
  const link = await page.getByTestId('invite-link').inputValue();
  await page.getByTestId('invite-link-copy').click();
  await expect(page.getByTestId('toast-info')).toContainText('Copied the link');
  await page.getByTestId('invite-close').click();
  await page.goto('http://10.1.2.3:5299/keys');
  await page.getByTestId('new-key-name').click();
  await page.keyboard.press('ControlOrMeta+V');
  await expect(page.getByTestId('new-key-name')).toHaveValue(link);
});

test('a link to hand to somebody opens for them, or says that it opens on this computer only', async ({ page }) => {
  await withTheKey(page);
  const invite = async () => {
    await page.goto('/users');
    await page.getByTestId('users-invite-btn').click();
    await page.getByTestId('invite-email').fill(`designer-${Date.now()}@example.com`);
    await page.getByTestId('invite-send').click();
  };
  const reset = async () => {
    await page.goto('/users');
    await page.getByTestId('user-reset-password-owner@example.com').click();
  };
  const links = [['invite', invite, /^\/invite\/\w+$/], ['reset', reset, /^\/reset-password\/\w+$/]] as const;
  // This gateway names localhost, and is open there.
  for (const [tid, make, path] of links) {
    await make();
    await expect(page.getByTestId(`${tid}-link`)).toHaveValue(/^http:\/\/localhost:5299\//);
    expect(new URL(await page.getByTestId(`${tid}-link`).inputValue()).pathname).toMatch(path);
    await expect(page.getByTestId(`${tid}-only-here`)).toContainText('this computer only');
    await expect(page.getByTestId(`${tid}-only-here`)).toContainText('LITEGEN__SERVER__PUBLIC_BASE_URL');
  }
  // One that knows the address others use, still open at localhost, as beside a proxy with the certificate.
  await page.route(u => /^\/v1\/users(\/[^/]+\/password-reset)?$/.test(u.pathname), async route => {
    if (route.request().method() !== 'POST') return route.fallback();
    const response = await route.fetch();
    await route.fulfill({ response, body: (await response.text()).replaceAll('http://localhost:5299', 'https://litegen.example.com') });
  });
  for (const [tid, make, path] of links) {
    await make();
    await expect(page.getByTestId(`${tid}-link`)).toHaveValue(/^https:\/\/litegen\.example\.com\//);
    expect(new URL(await page.getByTestId(`${tid}-link`).inputValue()).pathname).toMatch(path);
    await expect(page.getByTestId(`${tid}-only-here`)).toHaveCount(0);
  }
});

test('whoever is alone on their gateway and forgot the password gets back in as the page says', async ({ page }) => {
  await page.goto('/login');
  await page.getByTestId('login-forgot-link').click();
  const way = page.getByTestId('forgot-master-key');
  await expect(way).toContainText('LITEGEN__MASTER_KEY');
  await expect(way).toContainText('Use an API key');
  await page.getByTestId('forgot-back').click();
  await page.getByRole('button', { name: 'Use an API key' }).click();
  await page.getByTestId('login-key').fill(MASTER_KEY);
  await page.getByTestId('login-key-submit').click();
  await page.getByRole('link', { name: 'Users', exact: true }).click();
  await page.getByTestId('user-reset-password-owner@example.com').click();
  await page.goto(await page.getByTestId('reset-link').inputValue());
  await page.getByTestId('reset-password').fill(PASSWORD);
  await page.getByTestId('reset-confirm-password').fill(PASSWORD);
  await page.getByTestId('reset-submit').click();
  await expect(page.getByTestId('login-notice')).toContainText('Password changed');
  await page.getByTestId('login-email').fill('owner@example.com');
  await page.getByTestId('login-password').fill(PASSWORD);
  await page.getByTestId('login-submit').click();
  await expect(page.getByTestId('user-menu-role')).toContainText(/owner/i);
});

test('a gateway that names an address nobody else reaches is told on Overview and Connect, and the code there works', async ({ page }) => {
  await withTheKey(page);
  for (const path of ['/', '/connect']) {
    await page.goto(`http://10.1.2.3:5299${path}`);
    await expect(page.getByTestId('address-notice'), path).toContainText('LITEGEN__SERVER__PUBLIC_BASE_URL=http://10.1.2.3:5299');
  }
  await expect(page.getByTestId('connect-api-url')).toHaveText('http://10.1.2.3:5299');
  await expect(page.getByTestId('sample-code')).toContainText('http://10.1.2.3:5299/v1/images/generations');
  // On the computer it runs on, the address is right.
  await page.goto('http://localhost:5299/connect');
  await expect(page.getByTestId('connect-api-url')).toHaveText('http://localhost:5299');
  await expect(page.getByTestId('address-notice')).toHaveCount(0);
});

test('nobody can put the dashboard into a page of their own', async ({ page }) => {
  await page.route('http://10.1.2.3:5299/framed', route => route.fulfill({ contentType: 'text/html', body: '<iframe src="http://localhost:5299/login"></iframe>' }));
  await page.goto('http://10.1.2.3:5299/framed');
  await page.waitForTimeout(500);
  const inside = page.frames().find(f => f !== page.mainFrame());
  expect(await inside!.locator('[data-testid="login-submit"]').count()).toBe(0);
});
