import { test, expect, type Page } from '@playwright/test';
import { execFileSync } from 'node:child_process';
import { newMember, newOwner } from './support';

// From an account to the first picture (playwright.multitenant.config.ts): what
// Overview says to do first, and the requests it, a new key's banner and Connect
// hand out to copy. Each is run here as somebody would paste it.

/** What a terminal prints for `code`. */
const inAShell = (code: string, env: Record<string, string> = {}) =>
  execFileSync('sh', ['-c', code], { encoding: 'utf8', env: { PATH: process.env.PATH!, ...env } });

const step = (page: Page, name: 'vendor' | 'key' | 'request') => page.getByTestId(`get-started-${name}`);

test('a new organization is told what to do first, and each step ticks itself off', async ({ page }) => {
  const owner = await newOwner(page, 'First Steps Co');
  await page.goto('/');
  await expect(page.getByTestId('get-started')).toBeVisible();
  for (const name of ['vendor', 'key', 'request'] as const) await expect(step(page, name)).toHaveAttribute('data-done', 'false');
  await expect(step(page, 'vendor').getByRole('link', { name: /provider/i })).toHaveAttribute('href', '/providers');

  await step(page, 'key').getByRole('link', { name: /key/i }).click();
  await expect(page).toHaveURL(/\/keys$/);
  const { key } = await owner.call<{ key: string }>('POST', '/v1/keys', { name: 'my app', scopes: 'generate' });
  await page.goto('/');
  await expect(step(page, 'key')).toHaveAttribute('data-done', 'true');

  // The request as it stands there, pasted into a terminal that knows the key. The page notices it by itself.
  const command = await page.getByTestId('sample-code').innerText();
  expect(command).toContain('$LITEGEN_API_KEY');
  expect(inAShell(command, { LITEGEN_API_KEY: key })).toMatch(/"url":"http/);
  await expect(page.getByTestId('get-started')).toHaveCount(0, { timeout: 15_000 });
  await expect(page.locator('.stat-card').first()).toContainText('1');
  await page.reload();
  await expect(page.locator('.stat-card').first()).toContainText('1');
  await expect(page.getByTestId('get-started')).toHaveCount(0);
});

test('nobody is shown a step their role can’t take', async ({ page, browser }) => {
  const owner = await newOwner(page, 'Roles First Co');
  const [member, viewer] = [await newMember(browser, owner, 'member'), await newMember(browser, owner, 'viewer')];
  await member.page.goto('/');
  await expect(step(member.page, 'request')).toBeVisible();
  await expect(step(member.page, 'key')).toBeVisible();
  await expect(step(member.page, 'vendor'), 'vendor keys are an owner’s or an admin’s').toHaveCount(0);
  await viewer.page.goto('/');
  await expect(viewer.page.locator('.stat-card').first()).toBeVisible();
  await viewer.page.waitForLoadState('networkidle');
  await expect(viewer.page.getByTestId('get-started'), 'a viewer makes nothing').toHaveCount(0);
  await member.close();
  await viewer.close();
});

test('a new key comes with a request that works as it is, and both are gone with the page', async ({ page }) => {
  await newOwner(page, 'Banner Co');
  await page.goto('/keys');
  await page.getByTestId('new-key-name').fill('my app');
  await page.getByTestId('create-key-btn').click();
  const secret = await page.getByTestId('key-secret').innerText();
  const command = await page.getByTestId('sample-code').innerText();
  expect(command).toContain(secret);
  expect(inAShell(command)).toMatch(/"url":"http/);
  for (const [language, line] of [['typescript', 'new LiteGenClient('], ['python', 'from litegen import'], ['openai', 'from openai import OpenAI']]) {
    await page.getByTestId(`sample-tab-${language}`).click();
    await expect(page.getByTestId('sample-code')).toContainText(line);
    await expect(page.getByTestId('sample-code')).toContainText(secret);
  }
  await page.getByRole('link', { name: 'Models' }).click();
  // Until its code is there the page before stays.
  await expect(page.getByRole('heading', { name: 'Models', exact: true })).toBeVisible();
  await page.getByRole('link', { name: 'API keys' }).click();
  await expect(page.getByTestId('new-key-name')).toBeVisible();
  await expect(page.locator('body')).not.toContainText(secret);
  expect(await page.evaluate(() => JSON.stringify([{ ...localStorage }, { ...sessionStorage }]))).not.toContain(secret);

  // One that may not generate comes without: the request would be refused.
  await page.getByTestId('new-key-name').fill('reports');
  await page.getByTestId('new-key-preset-read_only').check();
  await page.getByTestId('create-key-btn').click();
  await expect(page.getByTestId('key-secret')).toBeVisible();
  await expect(page.getByTestId('sample-code')).toHaveCount(0);
});

test('Connect says where the API is, and how to call it', async ({ page }) => {
  const owner = await newOwner(page, 'Code Co');
  const { key } = await owner.call<{ key: string }>('POST', '/v1/keys', { name: 'my app', scopes: 'generate' });
  await page.goto('/connect');
  const address = await page.getByTestId('connect-api-url').innerText();
  const answer = await page.request.get(`${address}/v1/models?media_type=model3d`, { headers: { authorization: `Bearer ${key}` } });
  expect(answer.status(), address).toBe(200);
  expect(inAShell(await page.getByTestId('sample-code').innerText(), { LITEGEN_API_KEY: key })).toMatch(/"url":"http/);
});

test('a key made for an AI tool comes with the line its setup reads', async ({ page }) => {
  await newOwner(page, 'Tool Co');
  await page.goto('/connect');
  const lines: Array<[string, RegExp]> = [
    ['ai', /^export LITEGEN_API_KEY=(sk_live_\w+)$/],
    ['management', /^export LITEGEN_ADMIN_KEY=(sk_live_\w+)$/],
    ['ai_management', /^export LITEGEN_API_KEY=(sk_live_\w+) LITEGEN_ADMIN_KEY=\1$/],
  ];
  for (const [preset, line] of lines) {
    await page.getByTestId(`connect-preset-${preset}`).check();
    await page.getByTestId('connect-create-key').click();
    await expect(page.getByTestId('key-export')).toHaveText(line);
    expect(await page.getByTestId('key-export').innerText()).toContain(await page.getByTestId('key-secret').innerText());
  }
});

test('an address Claude and ChatGPT can’t reach is said on their tabs', async ({ page }) => {
  await newOwner(page, 'Local Co');
  await page.goto('/connect');
  await expect(page.getByTestId('connect-not-public'), 'Claude Code runs on this computer').toHaveCount(0);
  for (const tab of ['claude', 'chatgpt']) {
    await page.getByTestId(`connect-tab-${tab}`).click();
    await expect(page.getByTestId('connect-not-public')).toContainText('can’t reach');
    await expect(page.getByTestId('connect-not-public').getByRole('link')).toHaveAttribute('href', /self-hosting\.md/);
  }
  await page.route(u => u.pathname === '/v1/auth/config', async route => {
    const response = await route.fetch();
    await route.fulfill({ response, json: { ...(await response.json()), mcp: { ai_url: 'https://gen.example.com/api/mcp', admin_url: null, oauth: true } } });
  });
  await page.reload();
  await page.getByTestId('connect-tab-claude').click();
  await expect(page.getByTestId('connect-snippets')).toContainText('https://gen.example.com/api/mcp');
  await expect(page.getByTestId('connect-not-public')).toHaveCount(0);
});
