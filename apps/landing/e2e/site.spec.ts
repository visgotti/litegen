/**
 * What only a browser shows: that nothing is cut off on a phone, and that the
 * links, the menu and the search lead where they say.
 */
import { expect, test, type Page } from '@playwright/test';

const PHONE = { width: 390, height: 844 };

/** The rows of a list whose head is wider than its place, or lacks something it has on a wide screen. */
const cutOff = (page: Page, list: '#models' | '#rest') =>
  page.locator(`${list} li[id] > button`).evaluateAll((heads) =>
    heads
      .filter((head) => {
        const words = [...head.querySelectorAll<HTMLElement>('code, span')].filter((e) => e.textContent);
        return head.scrollWidth > head.clientWidth || words.some((e) => e.offsetParent === null || e.scrollWidth > e.clientWidth + 1);
      })
      .map((head) => head.parentElement?.id),
  );

test('on a phone and a tablet every model says its price and what it does, and every operation what it is for', async ({ page }) => {
  for (const width of [320, PHONE.width, 768]) {
    await page.setViewportSize({ width, height: 844 });
    for (const locale of ['en', 'es']) {
      await page.goto(`/${locale}/reference`);
      for (const list of ['#models', '#rest'] as const) {
        expect(await page.locator(`${list} li[id]`).count()).toBeGreaterThan(100);
        expect(await cutOff(page, list), `${locale} ${list} at ${width}`).toEqual([]);
      }
    }
  }
});

test('no page is wider than its screen', async ({ page }) => {
  for (const width of [320, 390, 768, 1024, 1440, 2560]) {
    await page.setViewportSize({ width, height: 900 });
    for (const path of ['/en', '/es', '/en/reference', '/nothing-here']) {
      await page.goto(path);
      expect(await page.evaluate(() => document.documentElement.scrollWidth), `${path} at ${width}`).toBeLessThanOrEqual(width);
    }
  }
});

test('on a phone the menu leads to the reference, and closes behind who follows it', async ({ page }) => {
  await page.setViewportSize(PHONE);
  await page.goto('/en');
  const menu = page.getByRole('navigation', { name: 'Menu' });
  await expect(menu).toBeHidden();
  const button = page.locator('summary[aria-label="Menu"]');
  await button.click();
  await menu.getByRole('link', { name: 'Quickstart' }).click();
  await expect(menu).toBeHidden();
  await expect(page.getByRole('heading', { name: 'Up and running in minutes' })).toBeInViewport();
  await button.click();
  await page.keyboard.press('Escape');
  await expect(menu).toBeHidden();
  await button.click();
  await menu.getByRole('link', { name: 'Reference' }).click();
  await expect(page).toHaveURL(/\/en\/reference$/);
  // Its own links are in the bar, on a phone too.
  await page.getByRole('navigation', { name: 'Reference' }).getByRole('link', { name: 'REST API' }).click();
  await expect(page.getByRole('heading', { name: 'REST API' })).toBeInViewport();
});

test('an address with a model or an operation in it opens that row, right below the bar', async ({ page }) => {
  for (const [id, inside] of [['openai/gpt-image-2.6-flare', 'Provider API docs'], ['bedrock/luma.ray-v2:0', 'Provider API docs'], ['create_api_key', 'Request body']]) {
    await page.goto('/en');
    await page.goto(`/en/reference#${id}`);
    const row = page.locator(`[id="${id}"]`);
    await expect(row).toContainText(inside);
    const bar = (await page.locator('header').first().boundingBox())!;
    await expect.poll(async () => Math.round((await row.boundingBox())!.y - bar.height)).toBeLessThan(40);
    expect((await row.boundingBox())!.y).toBeGreaterThanOrEqual(bar.height);
  }
});

test('opening a row puts it into the address, and a search never hides the row an address asks for', async ({ page }) => {
  await page.goto('/en/reference');
  const search = page.getByRole('searchbox').first();
  await search.fill('text to video');
  const all = page.getByRole('group', { name: 'What the model makes' }).getByRole('button', { name: /^All/ });
  const [found] = (await all.innerText()).match(/\d+/)!;
  expect(Number(found)).toBeGreaterThan(50);
  await page.getByRole('button', { name: /^3D/ }).click();
  await expect(page.locator('#models')).toContainText('No models match');
  await page.getByRole('button', { name: /^Video/ }).click();
  const row = page.locator('#models li[id]').first();
  const id = (await row.getAttribute('id'))!;
  await row.getByRole('button').first().click();
  expect(decodeURIComponent(new URL(page.url()).hash)).toBe(`#${id}`);
  await row.getByRole('button').first().click();
  expect(new URL(page.url()).hash).toBe('');

  await page.evaluate(() => { window.location.hash = 'openai/gpt-image-2.6-flare'; });
  await expect(page.locator('[id="openai/gpt-image-2.6-flare"]')).toContainText('Provider API docs');
  await expect(search).toHaveValue('');
});
