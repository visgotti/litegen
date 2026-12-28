import { test, expect } from '@playwright/test';
import crypto from 'node:crypto';
import { asks, backToClient, newMember, newOwner, withApiKey } from './support';

// The dashboard's Connect AI tools page on the hosted stack: the deployment's
// MCP endpoints, per-client setup, a key made for MCP, and the apps the person
// has connected through OAuth, which they can revoke.

const BACKEND = 'http://127.0.0.1:5199';
const PUBLIC = 'http://127.0.0.1:5274/api';
const PW = 'connect-e2e-password-123';
const REDIRECT = 'http://127.0.0.1:53111/callback';

test('Connect shows the endpoints and client setup, makes an MCP key, and lists and revokes connected apps', async ({ page, request }) => {
  const email = `connect-${Date.now()}@litegen.test`;
  await page.goto('/signup');
  await page.getByTestId('signup-org-name').fill('Connect org');
  await page.getByTestId('signup-email').fill(email);
  await page.getByTestId('signup-password').fill(PW);
  await page.getByTestId('signup-confirm-password').fill(PW);
  await page.getByTestId('signup-submit').click();
  await page.waitForURL('**/');

  await page.getByTestId('nav-connect').click();
  await expect(page.getByTestId('connect-ai-url')).toHaveText(`${PUBLIC}/mcp`);
  await expect(page.getByTestId('connect-admin-url')).toHaveText(`${PUBLIC}/admin/mcp`);

  // Each client's own setup, with this deployment's URL.
  await page.getByTestId('connect-tab-codex').click();
  await expect(page.getByTestId('connect-snippets')).toContainText('bearer_token_env_var = "LITEGEN_API_KEY"');
  await expect(page.getByTestId('connect-snippets')).toContainText(`url = "${PUBLIC}/mcp"`);
  await page.getByTestId('connect-tab-cursor').click();
  await expect(page.getByTestId('connect-install-cursor')).toHaveAttribute('href', /^cursor:\/\/anysphere\.cursor-deeplink\/mcp\/install\?name=litegen&config=/);
  await page.getByTestId('connect-tab-chatgpt').click();
  await expect(page.getByTestId('connect-snippets')).toContainText('OAuth');

  // A key for the AI endpoint, shown once.
  await page.getByTestId('connect-preset-ai').check();
  await page.getByTestId('connect-create-key').click();
  await expect(page.getByTestId('key-secret')).toHaveText(/^sk_live_/);

  // Connect an app through OAuth in this session, then see and revoke it here.
  const reg = await request.post(`${BACKEND}/oauth/register`, {
    data: { redirect_uris: ['http://127.0.0.1/callback'], client_name: 'E2E connect client' },
  });
  expect(reg.status()).toBe(201);
  const clientId = (await reg.json()).client_id;
  const verifier = crypto.randomBytes(32).toString('base64url');
  const params = new URLSearchParams({
    response_type: 'code',
    client_id: clientId,
    redirect_uri: REDIRECT,
    code_challenge: crypto.createHash('sha256').update(verifier).digest('base64url'),
    code_challenge_method: 'S256',
    scope: 'ai:read',
  });
  await page.goto(`/api/oauth/authorize?${params}`);
  const back = await backToClient(page, REDIRECT, () => page.getByTestId('consent-approve').click());
  const code = back.searchParams.get('code')!;
  const tokens = await request.post(`${BACKEND}/oauth/token`, {
    form: { grant_type: 'authorization_code', code, redirect_uri: REDIRECT, client_id: clientId, code_verifier: verifier },
  });
  expect(tokens.status()).toBe(200);

  await page.goto('/connect');
  const row = page.getByTestId('connected-app-row');
  await expect(row).toHaveCount(1);
  await expect(row).toContainText('E2E connect client');
  await expect(row).toContainText('ai:read');
  await asks(page, row.getByRole('button', { name: 'Revoke' }), ['E2E connect client'], 'DELETE', /^\/v1\/oauth\/grants\/[^/]+$/);
  await expect(page.getByTestId('connected-apps-empty')).toBeVisible();
});

test('whoever may make no key is told who does, and is led to no page they don’t have', async ({ page, browser }) => {
  const owner = await newOwner(page, 'Who Makes Keys Co');
  const viewer = await newMember(browser, owner, 'viewer');
  const app = await withApiKey(browser, (await owner.call<{ key: string }>('POST', '/v1/keys', { name: 'web', scopes: 'generate' })).key);
  for (const p of [viewer.page, app]) {
    await p.goto('/connect');
    await expect(p.getByTestId('connect-ai-url')).toBeVisible();
    await expect(p.getByTestId('connect-create-key')).toHaveCount(0);
    await expect(p.getByTestId('connect-key-from')).toHaveText('LITEGEN_API_KEY: ask an owner or admin for one, and set it in your environment.');
    await expect(p.locator('main').getByRole('link', { name: 'a key of its own' })).toHaveCount(0);
  }
  await page.goto('/connect');
  await expect(page.getByTestId('connect-key-from')).toContainText('create one below');
  await expect(page.locator('main').getByRole('link', { name: 'a key of its own' })).toHaveAttribute('href', '/keys');
  await viewer.close();
  await app.context().close();
});
