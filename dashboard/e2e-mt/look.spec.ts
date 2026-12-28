import { test, expect, type Page } from '@playwright/test';
import { DASHBOARD, MASTER_KEY, newMember, newOwner, rand, withApiKey } from './support';

// That the pages are of one piece (playwright.multitenant.config.ts): the frame
// around them, what they are called, how their fields stand, and how they write
// a time or the name of a thing.

const PHONE = { viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true };

/** Every address the menu leads to, and the tabs of the page that has some. */
async function pagesOf(page: Page): Promise<string[]> {
  const links = page.locator('.nav-list a');
  await expect(links.first()).toBeAttached();
  const paths = await links.evaluateAll(all => all.map(a => a.getAttribute('href')!));
  return paths.flatMap(path => (path === '/gateway' ? ['models', 'providers', 'routes', 'organizations', 'settings'].map(tab => `/gateway?tab=${tab}`) : [path]));
}

/** Open a page and wait until all it asks for is there. */
async function open(page: Page, path: string) {
  await page.goto(path);
  await page.waitForLoadState('networkidle');
  await expect(page.locator('.page-title').first(), path).toBeVisible();
  await expect(page.locator('main .loading'), path).toHaveCount(0);
}

/** What `look` finds wrong on each page, by its address. */
async function wrongOn(page: Page, paths: readonly string[], look: () => Promise<string[]>): Promise<Record<string, string[]>> {
  const wrong: Record<string, string[]> = {};
  for (const path of paths) {
    await open(page, path);
    const found = await look();
    if (found.length > 0) wrong[path] = found;
  }
  return wrong;
}

/** An organization with something on each of its pages. */
async function busyOrg(page: Page) {
  const owner = await newOwner(page, `Look ${rand()}`);
  await owner.call('POST', '/v1/keys', { name: 'Storefront', scopes: 'generate,read', token_quota: 5 });
  await owner.call('POST', `/v1/orgs/${owner.org}/members`, { email: `invited+${rand()}@litegen.test`, role: 'viewer' });
  await owner.call('POST', '/v1/end-users', { id: 'cust_1', limits: { max_budget_usd: 5, budget_duration: '1mo' } });
  await owner.call('PUT', `/v1/orgs/${owner.org}/limits`, { max_budget_usd: 50, budget_duration: '1mo' });
  await owner.call('POST', '/v1/images/generations', { model: 'mock/visual-image-gen', prompt: 'a cup' }, { 'x-litegen-end-user': 'cust_1' });
  return owner;
}

test('the bar of a small window is one line, with the account at its end, whatever the names in it', async ({ page, browser }) => {
  const owner = await newOwner(page, 'Northwind Trading Company of the Lower Valley');
  await owner.call('PATCH', `/v1/apps/${owner.app}`, { name: 'storefront-production-eu-west-1' });
  // On a phone each name stands under what it is the name of, beside the other.
  const phone = await browser.newContext({ baseURL: DASHBOARD, ...PHONE, storageState: await page.context().storageState() });
  const pocket = await phone.newPage();
  for (const org of ['Northwind Trading Company of the Lower Valley', 'Acme']) {
    await owner.call('PATCH', `/v1/orgs/${owner.org}`, { name: org });
    await open(pocket, '/models');
    const facts = await pocket.locator('.head-fact').evaluateAll(all => all.map(el => ({ said: el.textContent, over: el.scrollWidth - el.clientWidth, left: el.getBoundingClientRect().left, right: el.getBoundingClientRect().right })));
    expect(facts, org).toHaveLength(2);
    expect(facts.filter(f => f.over > 1).map(f => f.said), `what runs out of its place, ${org}`).toEqual([]);
    expect(facts[1].left, org).toBeGreaterThanOrEqual(facts[0].right);
  }
  await phone.close();
  for (const width of [900, 1024, 1280]) {
    await page.setViewportSize({ width, height: 768 });
    await open(page, '/models');
    const [bar, account] = [await boxOf(page, '.user-bar'), await boxOf(page, '.user-menu-toggle')];
    expect(bar.height, `${width} px`).toBe(64);
    expect(Math.round(account.x + account.width), `the account’s button, ${width} px`).toBe(width - 32);
    for (const name of await page.locator('.head-fact').all()) expect((await name.boundingBox())!.width, `${await name.innerText()}, ${width} px`).toBeGreaterThan(100);
  }
});

test('an application’s name of any length, without a space in it, pushes nothing off the page', async ({ page, browser }) => {
  const owner = await newOwner(page, 'Endless Co');
  const { id } = await owner.call<{ id: string }>('POST', `/v1/orgs/${owner.org}/apps`, { name: 'storefront'.repeat(20) });
  const phone = await browser.newContext({ baseURL: DASHBOARD, ...PHONE, storageState: await page.context().storageState() });
  for (const [p, wide] of [[page, 1280], [await phone.newPage(), 390]] as const) {
    await open(p, '/organization');
    expect(await p.evaluate(() => document.documentElement.scrollWidth), `the page, ${wide} px`).toBeLessThanOrEqual(wide);
    for (const button of [`app-rename-${id}`, `app-delete-${id}`]) {
      const { x, width } = (await p.getByTestId(button).boundingBox())!;
      expect(x + width, `${button}, ${wide} px`).toBeLessThanOrEqual(wide);
    }
  }
  await phone.close();
});

const boxOf = async (page: Page, selector: string) => (await page.locator(selector).first().boundingBox())!;

test('the bar is the head of the page: flush with its edges, and its line is the menu’s', async ({ page, browser }) => {
  await newOwner(page, 'Head Co');
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto('/models');
  await expect(page.locator('.page-title')).toBeVisible();
  const [bar, menu, name] = [await boxOf(page, '.user-bar'), await boxOf(page, '.sidebar'), await boxOf(page, '.sidebar-header')];
  const wide = await page.evaluate(() => document.documentElement.clientWidth);
  expect({ top: bar.y, left: bar.x, right: bar.x + bar.width, bottom: bar.y + bar.height }).toEqual({ top: 0, left: menu.x + menu.width, right: wide, bottom: name.y + name.height });

  // On a phone it goes on right under the bar with the name and the menu's button.
  const context = await browser.newContext({ baseURL: DASHBOARD, ...PHONE });
  const phone = await context.newPage();
  await newOwner(phone, `A name that is longer than the phone is wide ${rand()}`);
  await phone.goto('/models');
  await expect(phone.locator('.page-title')).toBeVisible();
  const [strip, above] = [await boxOf(phone, '.user-bar'), await boxOf(phone, '.sidebar')];
  expect({ top: strip.y, left: strip.x, width: strip.width }).toEqual({ top: above.y + above.height, left: 0, width: 390 });
  expect(strip.height, 'one line of it').toBeLessThanOrEqual(64);
  await context.close();
});

test('the menu stands under what one comes for, and a head with nothing under it isn’t there', async ({ page, browser }) => {
  const menuOf = (p: Page) => p.locator('.nav-list ul').evaluateAll(lists => Object.fromEntries(lists.map(list => {
    const head = document.getElementById(list.getAttribute('aria-labelledby') ?? '')?.textContent ?? '';
    return [head, [...list.querySelectorAll('a')].map(a => a.textContent)];
  })));
  const owner = await newOwner(page, 'Menu Co');
  await page.goto('/');
  await expect(page.locator('.nav-list a').first()).toBeVisible();
  expect(await menuOf(page)).toEqual({
    '': ['Overview'],
    Create: ['Playground', 'Generations', 'Models', 'Connect'],
    Monitor: ['Logs', 'Spend', 'Health', 'Audit'],
    Manage: ['API keys', 'Providers', 'Budgets', 'End users', 'Members', 'Organization'],
  });
  const viewer = await newMember(browser, owner, 'viewer');
  await viewer.page.goto('/');
  await expect(viewer.page.locator('.nav-list a').first()).toBeVisible();
  expect(Object.values(await menuOf(viewer.page)).flat()).not.toContain('Playground');
  await viewer.close();
  const operator = await withApiKey(browser, MASTER_KEY);
  await operator.goto('/models');
  await expect(operator.locator('.nav-list a').first()).toBeVisible();
  expect(await menuOf(operator)).toEqual({ Create: ['Models'], Monitor: ['Logs', 'Spend', 'Health', 'Audit'], Operate: ['Gateway'] });
  await operator.context().close();
});

test('every page is called what its entry in the menu is called, at the same place', async ({ page }) => {
  await newOwner(page, 'Names Co');
  await page.goto('/');
  const places = new Set<string>();
  await expect(page.locator('.nav-list a').first()).toBeVisible();
  for (const link of await page.locator('.nav-list a').all()) {
    const entry = (await link.innerText()).trim();
    await link.click();
    await expect(page.locator('.page-title').first(), entry).toHaveText(entry);
    const { x, y, height } = await boxOf(page, '.page-title');
    places.add([x, y, height].map(Math.round).join(' '));
  }
  expect([...places], 'one place for all of them').toHaveLength(1);
});

test('fields and buttons that stand in a row have one height, and a field one distance to its name', async ({ page, browser }) => {
  test.slow();
  await busyOrg(page);
  const uneven = (p: Page) => () => p.evaluate(() => {
    const wrong: string[] = [];
    const seen = (el: Element) => el.getBoundingClientRect().height > 0;
    const called = (el: Element) => `${el.tagName.toLowerCase()} ${el.getAttribute('data-testid') ?? el.textContent?.trim().slice(0, 30)}`;
    for (const el of document.querySelectorAll('main :is(input.input, select.input, .btn:not(.btn-small))')) {
      const high = Math.round(el.getBoundingClientRect().height * 10) / 10;
      if (seen(el) && high !== 36) wrong.push(`${called(el)} is ${high} px high`);
    }
    for (const field of document.querySelectorAll('main .field')) {
      const [name, control] = [field.querySelector('.field-label'), field.querySelector('.input')];
      if (!name || !control || !seen(control)) continue;
      const apart = Math.round((control.getBoundingClientRect().top - name.getBoundingClientRect().bottom) * 10) / 10;
      if (apart !== 4) wrong.push(`${called(control)} is ${apart} px below its name`);
    }
    // A control with a name beside or over it is a field, wherever it stands.
    for (const label of document.querySelectorAll('main label:not(.field, .toggle-row)')) if (label.querySelector('.input')) wrong.push(`${called(label)} is no field`);
    return wrong;
  });
  await page.goto('/');
  expect(await wrongOn(page, [...await pagesOf(page), '/account'], uneven(page))).toEqual({});
  const operator = await withApiKey(browser, MASTER_KEY);
  await operator.goto('/models');
  expect(await wrongOn(operator, await pagesOf(operator), uneven(operator))).toEqual({});
  await operator.context().close();
});

test('what a list is narrowed by stands in columns, and no field takes a row for itself', async ({ page }) => {
  await busyOrg(page);
  for (const width of [1440, 1280, 1024]) {
    await page.setViewportSize({ width, height: 900 });
    for (const path of ['/logs', '/generations', '/audit', '/spend']) {
      await open(page, path);
      const { bar, fields } = await page.locator('.filter-bar').evaluate(el => ({
        bar: el.getBoundingClientRect().width,
        fields: [...el.querySelectorAll('.field')].map(f => { const { x, y, width: wide } = f.getBoundingClientRect(); return { x: Math.round(x), y: Math.round(y), wide }; }),
      }));
      expect(Math.max(...fields.map(f => f.wide)), `${path} at ${width} px`).toBeLessThan(bar / 2);
      // Every row begins where the first does, and what stands below stands under something above.
      const first = fields.filter(f => f.y === fields[0].y).map(f => f.x);
      const starts = fields.filter(f => f.y !== fields[0].y).map(f => f.x);
      expect(starts.filter(x => !first.includes(x) && x < Math.max(...first)), `${path} at ${width} px`).toEqual([]);
    }
  }
});

test('a time is written one way, and a 3D model is called 3D', async ({ page, browser }) => {
  test.slow();
  await busyOrg(page);
  const unlike = (p: Page) => () => p.evaluate(() => {
    const said = document.querySelector('main')!.cloneNode(true) as HTMLElement;
    // What one copies into a request keeps the API's own words.
    said.querySelectorAll('code, pre, textarea').forEach(el => el.remove());
    return [...(said.textContent ?? '').matchAll(/\d{1,2}\/\d{1,2}\/\d{4}|model3d/g)].map(m => m[0]);
  });
  await page.goto('/');
  expect(await wrongOn(page, [...await pagesOf(page), '/models?type=model3d&all=1', '/account'], unlike(page))).toEqual({});
  const operator = await withApiKey(browser, MASTER_KEY);
  await operator.goto('/models');
  expect(await wrongOn(operator, await pagesOf(operator), unlike(operator))).toEqual({});
  await operator.context().close();
});

test('a list with nothing in it says so, and what to do, where one sees it on a phone too', async ({ browser }) => {
  const context = await browser.newContext({ baseURL: DASHBOARD, ...PHONE });
  const page = await context.newPage();
  await newOwner(page, `Nothing yet ${rand()}`);
  for (const [path, says] of [
    ['/logs', 'No requests yet'], ['/generations', 'No generations yet'], ['/keys', 'No API keys yet'], ['/end-users', 'No end users yet'], ['/budgets', 'No limits yet'], ['/members', 'No pending invitations'],
  ] as const) {
    await open(page, path);
    const nothing = page.locator('.empty', { hasText: says });
    await expect(nothing, path).toBeVisible();
    const { x, width } = (await nothing.boundingBox())!;
    expect(x >= 0 && x + width <= 390, `${path}: all of it is on the screen`).toBe(true);
  }
  // Narrowed to nothing, the way back is beside it.
  await page.goto('/logs?status=failed');
  await page.locator('.empty').getByRole('button', { name: 'Clear the filters' }).click();
  await expect(page).toHaveURL(/\/logs$/);
  await context.close();
});

test('what can be done to a row is on a phone’s screen with the row', async ({ browser }) => {
  const context = await browser.newContext({ baseURL: DASHBOARD, ...PHONE });
  const page = await context.newPage();
  const outside = (p: Page) => p.locator('main td .btn').evaluateAll(all => all.filter(el => {
    const { left, right } = el.getBoundingClientRect();
    return left < 0 || right > innerWidth;
  }).map(el => el.textContent));
  const owner = await busyOrg(page);
  await newMember(browser, owner, 'viewer').then(viewer => viewer.close());
  for (const path of ['/members', '/end-users']) {
    await open(page, path);
    await expect(page.locator('main td .btn').first(), path).toBeVisible();
    expect(await outside(page), path).toEqual([]);
  }
  await context.close();
  const operator = await withApiKey(browser, MASTER_KEY);
  await operator.setViewportSize(PHONE.viewport);
  for (const tab of ['models', 'providers', 'organizations']) {
    await open(operator, `/gateway?tab=${tab}`);
    await expect(operator.locator('main td .btn').first(), tab).toBeVisible();
    expect(await outside(operator), tab).toEqual([]);
  }
  await operator.context().close();
});

test('the figures of the Overview fill their rows', async ({ page }) => {
  await busyOrg(page);
  for (const width of [1440, 1024, 390]) {
    await page.setViewportSize({ width, height: 900 });
    await open(page, '/');
    const rows = await page.locator('.stat-card').evaluateAll(cards => {
      const byRow = new Map<number, number>();
      for (const { y, right } of cards.map(c => c.getBoundingClientRect())) byRow.set(Math.round(y), Math.max(byRow.get(Math.round(y)) ?? 0, Math.round(right)));
      return [...byRow.values()];
    });
    expect(new Set(rows).size, `at ${width} px every row ends where the others do: ${rows.join(', ')}`).toBe(1);
  }
});
