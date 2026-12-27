import { test, expect } from '@playwright/test';
import { newOwner, withApiKey, type Owner } from './support';

// Generations (playwright.multitenant.config.ts): each found by what was asked
// for, the list narrowed, and small pictures that are small to fetch too.

/** A clip that its vendor finishes with nothing in it. (A picture that fails has no row here, only one in the log.) */
async function brokenClip(owner: Owner): Promise<string> {
  const { id } = await owner.call<{ id: string }>('POST', '/v1/videos/generations', { model: 'mock/empty-video', prompt: 'nothing at all' });
  await expect.poll(async () => (await owner.call<{ status: string }>('GET', `/v1/generations/${id}`)).status, { timeout: 20_000 }).toBe('failed');
  return id;
}

test('a row says what was asked for, and the list is narrowed to a status, a type, a key or an end user', async ({ page }) => {
  const owner = await newOwner(page, 'Found Co');
  const ios = await owner.call<{ id: string; key: string }>('POST', '/v1/keys', { name: 'iOS app', scopes: 'generate' });
  const made = await page.request.post('/v1/images/generations', {
    headers: { authorization: `Bearer ${ios.key}`, 'x-litegen-end-user': 'alice' }, data: { model: 'mock/image-gen', prompt: 'a red fox in the snow' },
  });
  const fox = ((await made.json()) as { id: string }).id;
  const clip = (await owner.call<{ id: string }>('POST', '/v1/videos/generations', { model: 'mock/video-gen', prompt: 'a tide' })).id;
  const broken = await brokenClip(owner);
  const rows = page.locator('[data-testid^="gen-row-"]');
  await page.goto('/generations');
  await expect(page.getByTestId(`gen-row-${fox}`)).toContainText('a red fox in the snow');
  await expect(page.getByTestId(`gen-row-${clip}`)).toContainText('a tide');
  await expect(rows).toHaveCount(3);

  const only = async (id: string) => {
    await page.getByTestId('gen-filter-apply').click();
    await expect(rows).toHaveCount(1);
    await expect(page.getByTestId(`gen-row-${id}`)).toBeVisible();
    await page.getByTestId('gen-filter-clear').click();
    await expect(rows).toHaveCount(3);
  };
  await page.getByTestId('gen-filter-status').selectOption('failed');
  await only(broken);
  await page.getByTestId('gen-filter-media_type').selectOption('image');
  await only(fox);
  await page.getByTestId('gen-filter-key_id').selectOption({ label: 'iOS app' });
  await only(fox);
  await page.getByTestId('gen-filter-end_user').fill('alice');
  await only(fox);

  await page.getByTestId('gen-filter-model').selectOption('mock/video-gen');
  await page.getByTestId('gen-filter-from').fill('2026-01-01');
  await page.getByTestId('gen-filter-apply').click();
  await page.reload();
  await expect(rows, 'the filters stand in the address').toHaveCount(1);
  await expect(page.getByTestId('gen-filter-model')).toHaveValue('mock/video-gen');
});

test('one that failed says why in its row, and one opened shows its prompt whole and its id to copy', async ({ page, context }) => {
  const owner = await newOwner(page, 'Whole Co');
  const broken = await brokenClip(owner);
  const long = `a map ${'of an island '.repeat(20)}by night`;
  const { id } = await owner.call<{ id: string }>('POST', '/v1/images/generations', { model: 'mock/image-gen', prompt: long });
  await page.goto('/generations');
  const { error_message } = await owner.call<{ error_message: string }>('GET', `/v1/generations/${broken}`);
  await expect(page.getByTestId(`gen-row-${broken}`)).toContainText(error_message);
  await page.getByTestId(`gen-expand-${id}`).click();
  await expect(page.getByTestId(`gen-prompt-${id}`)).toHaveText(long);
  await context.grantPermissions(['clipboard-read', 'clipboard-write']);
  await page.getByTestId(`gen-copy-id-${id}`).click();
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(id);
});

test('the picture in a row is asked for small', async ({ page }) => {
  const owner = await newOwner(page, 'Small Co');
  const { id } = await owner.call<{ id: string }>('POST', '/v1/images/generations', { model: 'mock/visual-image-gen', prompt: 'a kite' });
  const { data: [row] } = await owner.call<{ data: Array<{ result_url: string }> }>('GET', '/v1/generations');
  const [small, whole] = [[] as string[], [] as string[]];
  page.on('request', r => {
    const { pathname, search } = new URL(r.url());
    if (pathname.endsWith(`/v1/generations/${id}/assets/0`)) small.push(search);
    if (r.url() === row.result_url) whole.push(r.url());
  });
  await page.goto('/generations');
  await expect.poll(() => page.getByTestId(`gen-thumb-${id}`).evaluate((el: HTMLImageElement) => el.complete && el.naturalWidth > 0)).toBe(true);
  expect(small).toEqual(['?thumbnail=true']);
  expect(await page.getByTestId(`gen-thumb-${id}`).evaluate((el: HTMLImageElement) => el.naturalWidth)).toBeLessThanOrEqual(96);
  expect(whole, 'the whole picture waits until it is opened').toEqual([]);
});

test('a key that may only generate finds what its application made, and is refused nothing on the page', async ({ page, browser }) => {
  const owner = await newOwner(page, 'Only Generates Co');
  const { key } = await owner.call<{ key: string }>('POST', '/v1/keys', { name: 'app', scopes: 'generate' });
  const { id } = await owner.call<{ id: string }>('POST', '/v1/images/generations', { model: 'mock/image-gen', prompt: 'a kite' });
  const app = await withApiKey(browser, key);
  const refused: string[] = [];
  app.on('response', r => { if (r.status() >= 400) refused.push(`${new URL(r.url()).pathname} ${r.status()}`); });
  await app.goto('/generations');
  await expect(app.getByTestId(`gen-row-${id}`)).toBeVisible();
  await app.waitForLoadState('networkidle');
  await expect(app.locator('.alert-error')).toHaveCount(0);
  expect(refused).toEqual([]);
  await app.context().close();
});
