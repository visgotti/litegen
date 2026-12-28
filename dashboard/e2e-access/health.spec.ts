import { createServer } from 'node:http';
import type { AddressInfo } from 'node:net';
import { test, expect } from '@playwright/test';
import { feature } from '../e2e/support';

// The Health page when a provider is down (FU-HEALTH503). `GET /health`
// answers 503 with the same body as its 200 (one entry per provider and
// modality, `status: degraded`), so the page shows that table in its
// not-healthy state rather than an error. The operator (the master key) sets
// openai up at runtime on a loopback port nothing listens on, so its check
// fails at once and no vendor is called; then on one that refuses the key, as
// OpenAI does a wrong one. The two read differently: only the second says
// anything about the key. The spec takes openai away again.
// A hosted tenant's 403 note is e2e-mt/roles.spec.ts's.

const BACKEND = 'http://127.0.0.1:5399';
const MASTER_KEY = 'access-e2e-master';
const auth = { authorization: `Bearer ${MASTER_KEY}` };

/** `GET /health` with a vendor whose account is empty, one that keeps failing, and one of whose keys is turned down. */
const TROUBLE = {
  status: 'degraded',
  version: { version: '9.8.7', commit: 'abc1234' },
  cache: { enabled: true, entries: 12 },
  circuits: [
    { provider: 'openai', model: 'openai/gpt-image-2', for_seconds: 40 },
    { provider: 'fal', model: null, for_seconds: 540 },
  ],
  providers: [
    {
      provider: 'openai', modality: 'image', healthy: true, key: 'accepted', no_credit: false, message: 'OpenAI accepted the key', latency_ms: 320, last_checked: new Date().toISOString(),
      keys: [{ name: '…1234', key: 'accepted', no_credit: false, message: 'OpenAI accepted the key', left_alone: null }],
      recent: { minutes: 15, requests: 9, failed: 8 },
    },
    {
      provider: 'google', modality: 'video', healthy: false, key: 'accepted', no_credit: true, message: 'Google accepted the key, but the account has no credit', latency_ms: 2210, last_checked: new Date().toISOString(),
      keys: [{ name: '…9999', key: 'accepted', no_credit: true, message: 'Google accepted the key, but the account has no credit', left_alone: null }],
      recent: { minutes: 15, requests: 0, failed: 0 },
    },
    {
      provider: 'replicate', modality: 'model3d', healthy: true, key: 'accepted', no_credit: false, message: '1 of 2 keys can be used. old: Replicate refused the key (HTTP 401)', latency_ms: 88, last_checked: new Date().toISOString(),
      keys: [
        { name: 'new', key: 'accepted', no_credit: false, message: 'Replicate accepted the key', left_alone: null },
        { name: 'old', key: 'refused', no_credit: false, message: 'Replicate refused the key (HTTP 401)', left_alone: { why: 'refused', for_seconds: 540 } },
      ],
      recent: { minutes: 15, requests: 12, failed: 0 },
    },
  ],
};

type Health = { status: string; providers: Array<{ provider: string; healthy: boolean; key: string; message?: string | null }> };

test("a provider that is down, or refuses its key: the Health page shows /health's 503 table, not an error", async ({ page, request }) => {
  await feature('The operator sets openai up on a port nothing answers');
  const setUpAt = async (api_base: string) => {
    const put = await request.put(`${BACKEND}/v1/admin/providers/openai`, {
      headers: auth,
      data: { api_key: 'sk-e2e-health-not-a-key', api_base },
    });
    expect(put.status(), await put.text()).toBe(200);
  };
  const refusing = createServer((_, res) => {
    res.writeHead(401, { 'content-type': 'application/json' });
    res.end(JSON.stringify({ error: { message: 'Incorrect API key provided' } }));
  });
  await new Promise<void>(up => refusing.listen(0, '127.0.0.1', up));
  try {
    await setUpAt('http://127.0.0.1:9');
    await feature('The Health page reads /health with the master key: 503, a provider down');
    await page.addInitScript(k => localStorage.setItem('litegen_api_key', k), MASTER_KEY);
    await page.goto('/');
    const answer = page.waitForResponse(r => new URL(r.url()).pathname === '/health');
    await page.getByRole('link', { name: 'Health', exact: true }).click();
    const res = await answer;
    expect(res.status(), 'a provider is down').toBe(503);
    const body = (await res.json()) as Health;
    expect(body.status).toBe('degraded');
    const down = body.providers.filter(p => !p.healthy);
    expect(down.map(p => p.provider)).toContain('openai');
    expect(new Set(down.map(p => p.key)), 'nothing answered, so the key is neither accepted nor refused').toEqual(new Set(['unknown']));

    await expect(page.locator('.notice-bad')).toHaveCount(0);
    await expect(page.getByTestId('health-overall')).toHaveText('degraded');
    await expect(page.getByTestId('health-overall')).toHaveClass(/\bred\b/);
    await expect(page.locator('table tbody tr')).toHaveCount(body.providers.length);
    await expect(page.locator('table .badge.pending', { hasText: 'not checked' })).toHaveCount(down.length);
    await expect(page.locator('table .badge.unhealthy')).toHaveCount(0);
    await expect(page.locator('table .badge.healthy')).toHaveCount(body.providers.length - down.length);
    await expect(page.locator('table')).toContainText(down[0].message!);
    await expect(page.getByTestId('health-liveness-badge')).toContainText('alive');
    await expect(page.getByTestId('health-readiness-badge')).toContainText('ready');
    await expect(page.getByRole('button', { name: 'Clear Cache' })).toBeVisible();

    await feature('openai answers and refuses the key: Refresh says so');
    await setUpAt(`http://127.0.0.1:${(refusing.address() as AddressInfo).port}/v1`);
    const refused = page.waitForResponse(r => new URL(r.url()).pathname === '/health');
    await page.getByRole('button', { name: 'Refresh' }).click();
    expect((await refused).status()).toBe(503);
    await expect(page.locator('table .badge.unhealthy', { hasText: 'key refused' })).toHaveCount(down.length);
    await expect(page.locator('table .badge.pending')).toHaveCount(0);
    await expect(page.locator('table')).toContainText('Incorrect API key provided');

    await feature('openai taken away: Refresh shows every provider healthy again');
    const removed = await request.delete(`${BACKEND}/v1/admin/providers/openai`, { headers: auth });
    expect(removed.status(), await removed.text()).toBe(200);
    const again = page.waitForResponse(r => new URL(r.url()).pathname === '/health');
    await page.getByRole('button', { name: 'Refresh' }).click();
    expect((await again).status()).toBe(200);
    await expect(page.getByTestId('health-overall')).toHaveText('healthy');
    await expect(page.getByTestId('health-overall')).toHaveClass(/\bgreen\b/);
    await expect(page.locator('table .badge.healthy')).toHaveCount(body.providers.length - down.length);
    await expect(page.locator('table .badge.unhealthy, table .badge.pending')).toHaveCount(0);
  } finally {
    refusing.close();
    await request.delete(`${BACKEND}/v1/admin/providers/openai`, { headers: auth });
  }
});

test('a model that keeps failing is left alone, and Health says so though its vendor takes the key', async ({ page, request }) => {
  await feature('A vendor that knows the key, and fails at every picture');
  const model = 'openai/gpt-image-2.5-flare';
  const vendor = createServer((asked, answer) => {
    asked.resume();
    const list = asked.url!.includes('/models');
    answer.writeHead(list ? 200 : 500, { 'content-type': 'application/json' });
    answer.end(JSON.stringify(list ? { object: 'list', data: [] } : { error: { message: 'The server had an error while processing your request' } }));
  });
  await new Promise<void>(up => vendor.listen(0, '127.0.0.1', up));
  try {
    const put = await request.put(`${BACKEND}/v1/admin/providers/openai`, { headers: auth, data: { api_key: 'sk-e2e-health-not-a-key', api_base: `http://127.0.0.1:${(vendor.address() as AddressInfo).port}/v1` } });
    expect(put.status(), await put.text()).toBe(200);
    const signup = await request.post(`${BACKEND}/v1/auth/signup`, { data: { email: `health-${Date.now()}@health.example`, password: 'Password123!', org_name: 'Health Co' } });
    expect(signup.ok(), await signup.text()).toBe(true);
    const { csrf_token } = (await (await request.get(`${BACKEND}/v1/auth/csrf`)).json()) as { csrf_token: string };
    const codes: string[] = [];
    while (codes.length < 10 && codes.at(-1) !== 'circuit_open') {
      const refused = await request.post(`${BACKEND}/v1/images/generations`, { headers: { 'x-csrf-token': csrf_token }, data: { model, prompt: 'a lighthouse' } });
      codes.push(((await refused.json()) as { error: { code: string } }).error.code);
    }
    expect(codes.at(-1), codes.join()).toBe('circuit_open');

    await feature('The Health page: the key is good, the model is left alone, and its requests failed');
    await page.addInitScript(k => localStorage.setItem('litegen_api_key', k), MASTER_KEY);
    await page.goto('/status');
    await expect(page.getByTestId('health-overall')).toHaveText('degraded');
    await expect(page.getByTestId('health-circuits')).toContainText(model);
    const openai = page.getByRole('row').filter({ has: page.getByText('openai', { exact: true }) }).filter({ hasText: 'image' });
    await expect(openai.locator('.badge.healthy')).toHaveText('healthy');
    await expect(openai).toContainText(`${codes.length} of ${codes.length} failed`);

    await feature('What failed, and why, is one press away');
    const rows = page.locator('[data-testid^="spend-log-row-"]');
    await page.getByTestId('health-circuits').getByRole('link').click();
    await expect(rows).toHaveCount(codes.length);
    // In whatever order: SQLite's log keeps the second a request came in, and all of these may have come in one.
    await expect(rows.filter({ hasText: 'The server had an error' })).toHaveCount(codes.length - 1);

    await feature('So are the ones that a vendor’s row counts, of its last minutes and by their type');
    await page.goBack();
    await openai.getByRole('link').click();
    await expect(page.getByTestId('spend-report-row').filter({ hasText: 'image' })).toContainText(`${codes.length} (100%)`);
    await expect(rows).toHaveCount(codes.length);
  } finally {
    vendor.close();
    await request.delete(`${BACKEND}/v1/admin/providers/openai`, { headers: auth });
  }
});

test('an account without credit is not shown as healthy, and each of several keys is told apart', async ({ page }) => {
  await page.addInitScript(k => localStorage.setItem('litegen_api_key', k), MASTER_KEY);
  await page.route(u => u.pathname === '/health', route => route.fulfill({ status: 503, contentType: 'application/json', body: JSON.stringify(TROUBLE) }));
  await page.goto('/status');
  const row = (provider: string) => page.getByRole('row').filter({ has: page.getByText(provider, { exact: true }) });

  await feature('What kept failing is left alone, and for how long yet');
  const circuits = page.getByTestId('health-circuits');
  await expect(circuits).toContainText('openai/gpt-image-2');
  await expect(circuits).toContainText('40 seconds');
  await expect(circuits).toContainText('every model');
  await expect(circuits).toContainText('about 9 minutes');
  await expect(circuits.getByRole('link').first()).toHaveAttribute('href', /^\/spend\?provider=openai&model=openai%2Fgpt-image-2&status=failed$/);

  await feature('An account without credit is no healthy one, and what failed lately is counted');
  await expect(row('google').locator('.badge.unhealthy')).toHaveText('no credit');
  await expect(page.locator('td:nth-child(3) .badge.healthy'), 'openai and replicate').toHaveCount(2);
  await expect(row('openai')).toContainText('8 of 9 failed');
  const failed = new URL((await row('openai').getByRole('link').getAttribute('href'))!, 'http://dashboard');
  expect([failed.pathname, failed.searchParams.get('provider'), failed.searchParams.get('status'), failed.searchParams.get('group')]).toEqual(['/spend', 'openai', 'failed', 'media_type']);
  const minutes = (Date.now() - Date.parse(failed.searchParams.get('from')!)) / 60_000;
  expect(minutes, 'since the minutes that the row names').toBeGreaterThan(14.9);
  expect(minutes).toBeLessThan(16);
  await expect(row('openai')).toContainText('320 ms');
  await expect(row('google')).toContainText('2.2 s');
  await expect(row('google')).toContainText('no requests');

  await feature('Of several keys each is named, and the one that is left alone');
  await expect(row('replicate')).toContainText('left alone for about 9 minutes: the provider refuses it');
  await expect(row('openai')).not.toContainText('…1234');

  await feature('Which litegen this is');
  await expect(page.getByTestId('health-version')).toContainText('9.8.7');
  await expect(page.getByTestId('health-version')).toContainText('abc1234');
});

test('a key saved under Providers has a row beside the gateway’s own at the same vendor', async ({ page }) => {
  const said: string[] = [];
  page.on('console', m => { if (m.type() === 'error' && m.text().includes('same key')) said.push(m.text()); });
  const own = { ...TROUBLE.providers[0], whose: 'gateway' };
  const saved = { ...own, whose: 'organization', healthy: false, key: 'refused', message: 'Saved under Providers: OpenAI refused the key (HTTP 401)' };
  await page.addInitScript(k => localStorage.setItem('litegen_api_key', k), MASTER_KEY);
  await page.route(u => u.pathname === '/health', route => route.fulfill({ status: 503, json: { ...TROUBLE, circuits: [], providers: [saved, own] } }));
  await page.goto('/status');
  const rows = page.locator('table tbody tr');
  await expect(rows).toHaveCount(2);
  await expect(rows.nth(0)).toContainText(/key refused.*Saved under Providers/);
  await expect(rows.nth(1)).toContainText(/healthy.*OpenAI accepted the key/);
  // Read again, as it is after a change: neither row takes the other's place.
  await page.getByRole('button', { name: 'Refresh' }).click();
  await expect(rows).toHaveCount(2);
  expect(said).toEqual([]);
});
