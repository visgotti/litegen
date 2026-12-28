import { test, expect, type Page } from '@playwright/test';
import { DASHBOARD, MASTER_KEY, newOwner, rand } from './support';

// The dashboard on a phone: every page has the screen to itself, the menu opens
// over it, and nothing hangs out over the edge where nobody can reach it.

const PHONE = { width: 390, height: 844 };

/** Every address the menu leads to. */
const pagesOf = async (page: Page) => {
  const links = page.locator('nav a');
  await expect(links.first()).toBeAttached();
  return links.evaluateAll(all => all.map(a => a.getAttribute('href')!));
};

/** What sticks out over the right edge, or squeezes the page: nothing, when it fits. */
async function misfits(page: Page): Promise<string[]> {
  return page.evaluate(() => {
    const wide = document.documentElement.clientWidth;
    const found: string[] = [];
    if (document.documentElement.scrollWidth > wide) found.push(`the page scrolls sideways: ${document.documentElement.scrollWidth} of ${wide} px`);
    const main = document.querySelector('main')!.getBoundingClientRect();
    if (main.width < wide * 0.9) found.push(`the page has ${Math.round(main.width)} of ${wide} px`);
    for (const el of document.querySelectorAll('.content :is(input, select, textarea, button, h2, h3, p)')) {
      // A table may be wider than the screen: it scrolls in its own box, unless its rows are stacked.
      const box = el.getBoundingClientRect();
      if (box.width === 0 || el.closest('.table-container, .tabs, pre')) continue;
      if (box.right > wide + 1 || box.left < -1) found.push(`${el.tagName.toLowerCase()} "${(el.textContent || el.getAttribute('placeholder') || el.getAttribute('data-testid') || '').trim().slice(0, 40)}" reaches ${Math.round(box.right)} px`);
    }
    for (const el of document.querySelectorAll('.table-container:has(> .stacks)')) {
      if (el.scrollWidth > el.clientWidth + 1) found.push(`stacked rows have ${el.scrollWidth - el.clientWidth} px to pull aside: "${el.textContent!.slice(0, 60)}"`);
    }
    return found;
  });
}

const settled = async (page: Page) => {
  await page.waitForLoadState('networkidle');
  await expect(page.locator('main .loading')).toHaveCount(0);
};

async function everyPageFits(page: Page) {
  await page.goto('/');
  const paths = await pagesOf(page);
  // The gateway's operator, who acts in no organization, has four.
  expect(paths.length).toBeGreaterThan(3);
  const wrong: Record<string, string[]> = {};
  for (const path of [...new Set([...paths, '/account'])]) {
    // By the address as a bookmark has it: every page, whoever serves the dashboard.
    await page.goto(path);
    await settled(page);
    const found = await misfits(page);
    if (found.length > 0) wrong[path] = found;
  }
  expect(wrong).toEqual({});
}

test('on a phone every page of an organization has the screen to itself', async ({ browser }) => {
  const context = await browser.newContext({ baseURL: DASHBOARD, viewport: PHONE, hasTouch: true, isMobile: true });
  const page = await context.newPage();
  // Long names are what a narrow page is tried by.
  const owner = await newOwner(page, `The organization with a name that goes on ${rand()}`);
  await owner.call('POST', '/v1/keys', { name: 'a key whose name is longer than the phone is wide', scopes: 'generate,read' });
  await owner.call('POST', '/v1/end-users', { id: 'a-customer-whose-id-is-longer-than-the-phone-is-wide', alias: 'A customer whose name goes on as well, for as long as it takes' });
  await owner.call('POST', `/v1/orgs/${owner.org}/members`, { email: 'somebody.with.an.address.longer.than.the.phone.is.wide@example.com', role: 'viewer' });
  await everyPageFits(page);
  await context.close();
});

test('on a phone a new key’s secret, and what to do with it, stay on the screen', async ({ browser }) => {
  const context = await browser.newContext({ baseURL: DASHBOARD, viewport: PHONE, hasTouch: true, isMobile: true });
  const page = await context.newPage();
  await newOwner(page, `Key in hand ${rand()}`);
  for (const [path, make, shown] of [['/keys', 'create-key-btn', ['key-public-id', 'key-secret']], ['/connect', 'connect-create-key', ['key-secret', 'key-export']]] as const) {
    await page.goto(path);
    if (path === '/keys') await page.getByTestId('new-key-name').fill('phone');
    await page.getByTestId(make).click();
    await expect(page.getByTestId('key-secret')).toBeVisible();
    expect(await misfits(page), path).toEqual([]);
    for (const id of shown) {
      const box = (await page.getByTestId(id).boundingBox())!;
      expect(box.x + box.width, `${path} ${id}`).toBeLessThanOrEqual(PHONE.width);
    }
  }
  await context.close();
});

test('on a phone the pages of the gateway fit too', async ({ browser }) => {
  const context = await browser.newContext({ baseURL: DASHBOARD, viewport: PHONE, hasTouch: true, isMobile: true });
  await context.addInitScript(key => localStorage.setItem('litegen_api_key', key), MASTER_KEY);
  const page = await context.newPage();
  await everyPageFits(page);
  await page.goto('/gateway');
  for (const tab of await page.getByRole('tab').all()) {
    await tab.click();
    await settled(page);
    expect(await misfits(page), await tab.innerText()).toEqual([]);
  }
  await context.close();
});

test('on a phone the head names where a key acts and which key it is, each beside the others', async ({ browser, page: ownersPage }) => {
  const owner = await newOwner(ownersPage, `Pocket studio ${rand()}`);
  const { key } = await owner.call<{ key: string }>('POST', '/v1/keys', { name: 'Production web app', scopes: 'generate,read' });
  const context = await browser.newContext({ baseURL: DASHBOARD, viewport: PHONE, hasTouch: true, isMobile: true });
  await context.addInitScript(k => localStorage.setItem('litegen_api_key', k), key);
  const page = await context.newPage();
  await page.goto('/');
  const facts = page.locator('.user-bar .head-fact');
  await expect(facts).toHaveCount(3);
  const boxes = await facts.evaluateAll(all => all.map(el => {
    const { left, right, top, bottom } = el.getBoundingClientRect();
    return { said: el.textContent!, left, right, top, bottom, over: el.scrollWidth - el.clientWidth };
  }));
  expect(boxes.filter(b => b.over > 1 || b.right > PHONE.width).map(b => b.said), 'what runs out of its place').toEqual([]);
  const across = boxes.flatMap((a, i) => boxes.slice(i + 1).filter(b => a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom).map(b => `${a.said} / ${b.said}`));
  expect(across, 'one over another').toEqual([]);
  await expect(page.getByTestId('auth-status')).toHaveText('the API key “Production web app”');
  expect(await page.getByTestId('auth-status').evaluate(el => el.scrollWidth - el.clientWidth), 'which key it is stands there whole').toBeLessThanOrEqual(1);
  await context.close();
});

test('the menu of a phone opens over the page and closes by itself', async ({ browser }) => {
  const context = await browser.newContext({ baseURL: DASHBOARD, viewport: PHONE, hasTouch: true, isMobile: true });
  const page = await context.newPage();
  await newOwner(page, `Pocket ${rand()}`);
  await page.goto('/');
  const toggle = page.getByTestId('menu-toggle');
  const keys = page.getByRole('navigation').getByRole('link', { name: 'API keys' });
  await expect(toggle).toHaveAttribute('aria-expanded', 'false');
  await expect(keys).toBeHidden();

  await toggle.click();
  await expect(toggle).toHaveAttribute('aria-expanded', 'true');
  await expect(keys).toBeVisible();
  await keys.click();
  await expect(page.getByRole('heading', { name: 'API keys' })).toBeVisible();
  await expect(keys, 'choosing a page closes the menu').toBeHidden();

  // The keyboard's way out, and back to where it came from.
  await toggle.click();
  await page.keyboard.press('Escape');
  await expect(keys).toBeHidden();
  await expect(toggle).toBeFocused();
  await context.close();
});

test('on a wide screen the menu stays in view beside a long page', async ({ page }) => {
  await newOwner(page, `Wide ${rand()}`);
  await page.goto('/models');
  await expect(page.locator('tbody tr').nth(20)).toBeAttached();
  await expect(page.getByTestId('menu-toggle')).toBeHidden();
  await page.evaluate(() => window.scrollTo(0, document.documentElement.scrollHeight));
  await expect.poll(() => page.evaluate(() => window.scrollY)).toBeGreaterThan(400);
  await expect(page.getByRole('navigation').getByRole('link', { name: 'Overview' })).toBeInViewport();
});
