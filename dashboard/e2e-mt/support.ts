import { expect, type Browser, type BrowserContext, type Locator, type Page, type Request } from '@playwright/test';

export { chooseModel } from '../e2e/support';

// What the hosted suites share (playwright.multitenant.config.ts): people and
// orgs made through the API, so a test starts on the page it is about.

/** The litegen server itself, past the dashboard's dev proxy. */
export const BACKEND = 'http://127.0.0.1:5199';
export const DASHBOARD = 'http://127.0.0.1:5274';
/** LITEGEN__MASTER_KEY in playwright.multitenant.config.ts. */
export const MASTER_KEY = 'mt-master-key';
export const PW = 'super-secret-password-123';
export const rand = () => Math.random().toString(36).slice(2, 10);
/** A day as the pages write it: "Dec 27", with its year where that is another one than this. */
export const dayText = (at: Date, timeZone?: string) => (
  at.toLocaleDateString('en-US', { month: 'short', day: 'numeric', timeZone, ...(at.getFullYear() !== new Date().getFullYear() && { year: 'numeric' }) }));

/** An hour as the pages write it: "Dec 27, 9:00 AM". */
export const hourText = (at: Date, timeZone?: string) => (
  at.toLocaleString('en-US', { month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit', timeZone, ...(at.getFullYear() !== new Date().getFullYear() && { year: 'numeric' }) }));

export type Call = <T = unknown>(method: string, path: string, data?: unknown, headers?: Record<string, string>) => Promise<T>;

/** The API as whoever is signed in on `page`: their cookie and CSRF token, and the answer's JSON. */
export function apiOf(page: Page): Call {
  return async <T>(method: string, path: string, data?: unknown, headers: Record<string, string> = {}) => {
    const csrf = method === 'GET' ? null : ((await (await page.request.get(`${DASHBOARD}/v1/auth/csrf`)).json()) as { csrf_token: string }).csrf_token;
    const res = await page.request.fetch(`${DASHBOARD}${path}`, { method, data, headers: { ...(csrf ? { 'x-csrf-token': csrf } : {}), ...headers } });
    const text = await res.text();
    expect(res.ok(), `${method} ${path}: ${res.status()} ${text}`).toBe(true);
    return (text ? JSON.parse(text) : undefined) as T;
  };
}

export interface Owner {
  email: string;
  org: string;
  app: string;
  call: Call;
}

/** Sign up the owner of a new org, signed in on `page`. */
export async function newOwner(page: Page, orgName: string): Promise<Owner> {
  const email = `owner+${rand()}@litegen.test`;
  const signup = await page.request.post(`${DASHBOARD}/v1/auth/signup`, { data: { email, password: PW, org_name: orgName } });
  expect(signup.ok(), await signup.text()).toBe(true);
  const call = apiOf(page);
  const me = await call<{ active_org: string; active_app: string }>('GET', '/v1/auth/me');
  return { email, org: me.active_org, app: me.active_app, call };
}

/** Open a key's own panel on the API keys page: what one does with it is there. */
export async function openKey(page: Page, id: string) {
  await page.getByTestId(`key-open-${id}`).click();
  await expect(page.getByTestId('key-panel')).toBeVisible();
}

/** An image that the vendor fails to make, asked for as `owner`: the id of its row in the log, whose error says "mock job failed". */
export async function brokenImage(owner: Owner, headers: Record<string, string> = {}): Promise<string> {
  // The failure is the answer, so this one can't go through `call`, which wants a good one.
  await owner.call('POST', '/v1/images/generations', { model: 'mock/image-gen', prompt: 'a cup job_ms=1 job_fails' }, headers).then(
    () => { throw new Error('the mock made it after all'); },
    e => { if (!String(e).includes('mock job failed')) throw e; });
  const { data } = await owner.call<{ data: Array<{ id: string }> }>('GET', '/v1/logs?status=failed&per_page=1', undefined, headers);
  return data[0].id;
}

/** Another org of the same person's, with its first app. */
export async function anotherOrg(owner: Owner, name: string): Promise<{ org: string; app: string }> {
  const { id } = await owner.call<{ id: string }>('POST', '/v1/orgs', { name });
  const [app] = await owner.call<Array<{ id: string }>>('GET', `/v1/orgs/${id}/apps`);
  return { org: id, app: app.id };
}

/** Someone new in the owner's org with `role`, signed in in a browser of their own. */
export async function newMember(browser: Browser, owner: Owner, role: 'admin' | 'member' | 'viewer'): Promise<{ page: Page; email: string; id: string; call: Call; close: () => Promise<void> }> {
  const email = `${role}+${rand()}@litegen.test`;
  const { token } = await owner.call<{ token: string }>('POST', `/v1/orgs/${owner.org}/members`, { email, role });
  const context: BrowserContext = await browser.newContext({ baseURL: DASHBOARD });
  const page = await context.newPage();
  const accepted = await page.request.post(`${DASHBOARD}/v1/auth/invitations/${token}/accept`, { data: { password: PW } });
  expect(accepted.ok(), await accepted.text()).toBe(true);
  const call = apiOf(page);
  const { user } = await call<{ user: { id: string } }>('GET', '/v1/auth/me');
  return { page, email, id: user.id, call, close: () => context.close() };
}

/** Open the dashboard with an API key already saved, as its sign-in keeps it. */
export async function withApiKey(browser: Browser, key: string): Promise<Page> {
  const context = await browser.newContext({ baseURL: DASHBOARD });
  await context.addInitScript(k => { if (!sessionStorage.getItem('seeded')) { sessionStorage.setItem('seeded', '1'); localStorage.setItem('litegen_api_key', k); } }, key);
  return context.newPage();
}

/** The organization the pages act in, as the bar names it: the one chosen, or the only one there is. */
export const actsIn = (page: Page) => page.locator('[data-testid="org-switcher"] option:checked, strong[data-testid="org-switcher"]');

/** Every request `page` sends to `path` with one of `methods` from here on. */
export function sent(page: Page, methods: string[], path: RegExp): string[] {
  const seen: string[] = [];
  page.on('request', r => {
    const { pathname } = new URL(r.url());
    if (methods.includes(r.method()) && path.test(pathname)) seen.push(`${r.method()} ${pathname}`);
  });
  return seen;
}

/** A press of the mouse on the middle of `at`: the `nth` of one series, as the browser counts a double click. */
export async function press(page: Page, at: Locator, nth = 1) {
  const { x, y, width, height } = (await at.boundingBox())!;
  await page.mouse.move(x + width / 2, y + height / 2);
  await page.mouse.down({ clickCount: nth });
  await page.mouse.up({ clickCount: nth });
}

/** A double click as a person makes one: its second press comes a moment later, on whatever stands there by then. */
export async function doubleClick(page: Page, at: Locator) {
  await at.scrollIntoViewIfNeeded();
  await press(page, at);
  await page.waitForTimeout(150);
  await page.mouse.down({ clickCount: 2 });
  await page.mouse.up({ clickCount: 2 });
}

/** The one dialog that asks before something irreversible. */
export const dialog = (page: Page) => page.getByTestId('confirm-dialog');

/** Click `button`: it asks (naming each of `names`), Cancel sends nothing, OK sends `method path`. */
export async function asks(page: Page, button: Locator, names: string[], method: string, path: RegExp, typed?: string) {
  const calls = sent(page, [method], path);
  await button.click();
  for (const name of names) await expect(dialog(page)).toContainText(name);
  await page.getByTestId('confirm-cancel').click();
  await expect(dialog(page)).toHaveCount(0);
  await page.waitForTimeout(150);
  expect(calls, `${method} ${path} waits for the answer`).toEqual([]);

  await button.click();
  if (typed) {
    await expect(page.getByTestId('confirm-ok')).toBeDisabled();
    await page.getByTestId('confirm-typed').fill(typed);
  }
  const answered = page.waitForResponse(r => r.request().method() === method && path.test(new URL(r.url()).pathname));
  await page.getByTestId('confirm-ok').click();
  const answer = await answered;
  expect(answer.ok(), await answer.text().catch(() => '')).toBe(true);
  await expect(dialog(page)).toHaveCount(0);
}

/** Answer `path` with a 500 until the returned function is called. */
export async function failing(page: Page, path: RegExp, method = 'GET') {
  let broken = true;
  await page.route(u => path.test(u.pathname), route => (
    broken && route.request().method() === method
      ? route.fulfill({ status: 500, json: { error: { message: 'the database is away', type: 'internal_error' } } })
      : route.fallback()));
  return () => { broken = false; };
}

/** Refuse every `method path`, as the server refuses what somebody may not do. */
export const refuse = (page: Page, path: RegExp, method: string, status = 403, code?: string) => page.route(u => path.test(u.pathname), route => (
  route.request().method() === method
    ? route.fulfill({ status, json: { error: { message: 'refused by the server', type: 'permission_error', code } } })
    : route.fallback()));

/**
 * Waits until all that a press inside `page` asks for is answered: nothing is under way, and nothing was asked for a
 * while. (`networkidle` is over for good once a page has loaded, and says nothing of what comes after.)
 */
export function answers(page: Page): () => Promise<void> {
  const waiting = new Set<Request>();
  let last = 0;
  const seen = (waits: boolean) => (r: Request) => {
    last = Date.now();
    if (waits) waiting.add(r);
    else waiting.delete(r);
  };
  page.on('request', seen(true));
  page.on('requestfinished', seen(false));
  page.on('requestfailed', seen(false));
  return async () => {
    last = Date.now();
    await expect.poll(() => waiting.size === 0 && Date.now() - last > 300, { intervals: [50], timeout: 15_000 }).toBe(true);
  };
}

/** A vendor's word on a key. `no credit`: it takes the key, and the account can't pay. */
type Verdict = 'accepted' | 'refused' | 'unknown' | 'no credit';

/**
 * What the vendors say of the keys they are shown, without asking one: the keys
 * of these tests are made up, and the server would show them to the real ones.
 * `verdicts` by provider, and nothing learned of any other. Returns what was asked.
 */
export async function vendorsSay(page: Page, verdicts: Record<string, [Verdict, string]> = {}): Promise<string[]> {
  const asked: string[] = [];
  const of = (provider: string) => {
    const [said, message] = verdicts[provider] ?? ['unknown', `${provider} was not asked`];
    const no_credit = said === 'no credit';
    return { verdict: no_credit ? 'accepted' : said, no_credit, message };
  };
  await page.route(u => /\/check$/.test(u.pathname), route => {
    const { pathname } = new URL(route.request().url());
    const provider = pathname.split('/').at(-2)!;
    asked.push(pathname);
    return route.fulfill({ json: { vendor: of(provider) } });
  });
  await page.route(u => u.pathname === '/health', route => {
    asked.push('/health');
    const providers = Object.keys(verdicts).map(provider => {
      const { verdict: key, ...more } = of(provider);
      return { provider, modality: 'image', healthy: key === 'accepted' && !more.no_credit, key, ...more, latency_ms: 80, last_checked: new Date().toISOString() };
    });
    return route.fulfill({ status: 200, json: { status: 'healthy', providers, cache: { enabled: false, entries: 0 } } });
  });
  return asked;
}

/**
 * An MCP client that wants the browser back at `redirect` and shows a page
 * there. `press` sends it off; resolves to the address it came back with.
 */
export async function backToClient(page: Page, redirect: string, press: () => Promise<void>): Promise<URL> {
  await page.route(u => u.href.startsWith(redirect), route => route.fulfill({ contentType: 'text/html', body: 'Back in the app' }));
  await press();
  await page.waitForURL(u => u.href.startsWith(redirect));
  return new URL(page.url());
}

/** Hold the answers to `path` until `release`, as a slow line would. */
export async function hold(page: Page, path: RegExp, method = 'GET') {
  let release = () => {};
  const gate = new Promise<void>(open => { release = open; });
  await page.route(u => path.test(u.pathname), async route => {
    if (route.request().method() !== method) return route.fallback();
    const response = await route.fetch();
    await gate;
    await route.fulfill({ response }).catch(() => { /* the page has moved on */ });
  });
  return () => release();
}

export type Listed = { id: string; provider: string; is_available: boolean };

/** The models as the API lists them, those available here that `runs` says. */
export const listing = (page: Page, runs: (m: Listed) => boolean) => page.route(u => u.pathname === '/v1/models', async route => {
  const response = await route.fetch();
  const body = (await response.json()) as { data: Listed[] };
  await route.fulfill({ response, json: { ...body, data: body.data.map(m => ({ ...m, is_available: runs(m) })) } });
});
