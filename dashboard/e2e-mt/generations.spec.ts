import { test, expect } from '@playwright/test';
import { dayText, newMember, newOwner, withApiKey, type Owner } from './support';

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
  // The page asks for it at its own address, whatever the link begins with.
  const file = new URL(row.result_url).pathname.split('/').at(-1)!;
  const [small, whole] = [[] as string[], [] as string[]];
  page.on('request', r => {
    const { pathname, search } = new URL(r.url());
    if (pathname.endsWith(`/v1/generations/${id}/assets/0`)) small.push(search);
    if (pathname.endsWith(`/${file}`)) whole.push(r.url());
  });
  await page.goto('/generations');
  await expect.poll(() => page.getByTestId(`gen-thumb-${id}`).evaluate((el: HTMLImageElement) => el.complete && el.naturalWidth > 0)).toBe(true);
  expect(small).toEqual(['?thumbnail=true']);
  expect(await page.getByTestId(`gen-thumb-${id}`).evaluate((el: HTMLImageElement) => el.naturalWidth)).toBeLessThanOrEqual(96);
  expect(whole, 'the whole picture waits until it is opened').toEqual([]);
  await page.getByTestId(`gen-expand-${id}`).click();
  await expect.poll(() => whole.length).toBe(1);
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
  await expect(app.locator('.notice-bad')).toHaveCount(0);
  expect(refused).toEqual([]);
  await app.context().close();
});

test('the list is narrowed to one person’s and to a tag, as the log is, and both stand in the address', async ({ page, browser }) => {
  const owner = await newOwner(page, 'Persons Co');
  const member = await newMember(browser, owner, 'member');
  try {
    const theirs = (await member.call<{ id: string }>('POST', '/v1/images/generations', { model: 'mock/image-gen', prompt: 'a heron' }, { 'x-litegen-tags': 'spring' })).id;
    const mine = (await owner.call<{ id: string }>('POST', '/v1/images/generations', { model: 'mock/image-gen', prompt: 'a kite' })).id;
    const rows = page.locator('[data-testid^="gen-row-"]');
    await page.goto('/generations');
    await expect(rows).toHaveCount(2);
    await page.getByTestId('gen-filter-user_id').selectOption({ label: member.email });
    await page.getByTestId('gen-filter-apply').click();
    await expect(rows).toHaveCount(1);
    await expect(page.getByTestId(`gen-row-${theirs}`)).toBeVisible();
    await expect(page).toHaveURL(new RegExp(`user_id=${member.id}`));
    await page.getByTestId('gen-filter-clear').click();
    await page.getByTestId('gen-filter-user_id').selectOption({ label: owner.email });
    await page.getByTestId('gen-filter-apply').click();
    await expect(page.getByTestId(`gen-row-${mine}`)).toBeVisible();
    await expect(rows).toHaveCount(1);
    await page.getByTestId('gen-filter-clear').click();
    await page.getByTestId('gen-filter-tag').fill('spring');
    await page.getByTestId('gen-filter-apply').click();
    await expect(rows).toHaveCount(1);
    await page.reload();
    await expect(page.getByTestId('gen-filter-tag')).toHaveValue('spring');
    await expect(page.getByTestId(`gen-row-${theirs}`)).toBeVisible();

    // A Member finds only their own: there is nobody to choose.
    await member.page.goto('/generations');
    await expect(member.page.getByTestId('gen-filter-tag')).toBeVisible();
    await expect(member.page.getByTestId('gen-filter-user_id')).toHaveCount(0);
  } finally {
    await member.close();
  }
});

test('a result says until when its files are kept, in the Playground, under Generations and in the log, and nothing where they stay', async ({ page }) => {
  const owner = await newOwner(page, 'Kept Co');
  const until = async (id: string) => (await owner.call<{ files_kept_until?: string }>('GET', `/v1/generations/${id}`)).files_kept_until;
  // Nobody has said how long: this gateway's own disk does.
  await page.goto('/playground?model=mock/mesh-3d');
  await page.getByTestId('playground-prompt').fill('a cube');
  await page.getByTestId('playground-generate').click();
  await expect(page.getByTestId('playground-said')).toContainText(/ · kept until \w+ \d+/, { timeout: 60_000 });
  const { data: [mesh] } = await owner.call<{ data: Array<{ id: string }> }>('GET', '/v1/generations');
  await expect(page.getByTestId('playground-said')).toContainText(`kept until ${dayText(new Date((await until(mesh.id))!))}`);
  await page.getByTestId('pg-mode-compare').click();
  await page.getByTestId('pg-model-mock/image-gen').locator('input').check();
  await page.getByTestId('pg-generate').click();
  await expect(page.getByTestId('pg-tile-mock/image-gen')).toContainText(/kept until \w+ \d+/, { timeout: 60_000 });
  await page.getByTestId('pg-tile-open-mock/image-gen').click();
  await expect(page.getByTestId('large-result')).toContainText(/kept until \w+ \d+/);

  // The application says it now, of what was made before too.
  const keep = (retention_days: number) => owner.call('PUT', `/v1/apps/${owner.app}/access`, { retention_days });
  await keep(3);
  const { id } = await owner.call<{ id: string }>('POST', '/v1/images/generations', { model: 'mock/image-gen', prompt: 'a kite' });
  const said = `kept until ${dayText(new Date((await until(id))!))}`;
  await page.goto('/generations');
  for (const of of [id, mesh.id]) {
    await page.getByTestId(`gen-expand-${of}`).click();
    await expect(page.getByTestId(`gen-detail-${of}`)).toContainText(said);
  }
  const inTheLog = async () => {
    await page.goto(`/logs?log=${id}`);
    await page.getByTestId('trace-tab-visual').click();
    await expect(page.getByTestId('trace-visual-download')).toBeVisible();
  };
  await inTheLog();
  await expect(page.getByTestId('trace-panel')).toContainText(said);

  await keep(0);
  await page.goto('/generations');
  await page.getByTestId(`gen-expand-${id}`).click();
  await expect(page.getByTestId(`gen-media-${id}-download`)).toBeVisible();
  await expect(page.getByTestId(`gen-detail-${id}`)).not.toContainText('kept until');
  await inTheLog();
  await expect(page.getByTestId('trace-panel')).not.toContainText('kept until');
});

test('a picture that a key may not open is no torn one: the page says whose it is to open', async ({ page, browser }) => {
  const owner = await newOwner(page, 'Private Pictures Co');
  await owner.call('PUT', `/v1/apps/${owner.app}/access`, { mode: 'private' });
  const maker = await owner.call<{ key: string }>('POST', '/v1/keys', { name: 'maker', scopes: 'generate,read' });
  const other = await owner.call<{ key: string }>('POST', '/v1/keys', { name: 'other', scopes: 'generate,read' });
  const made = await page.request.post('/v1/images/generations', { headers: { authorization: `Bearer ${maker.key}` }, data: { model: 'mock/visual-image-gen', prompt: 'a kite' } });
  const { id } = (await made.json()) as { id: string };
  const app = await withApiKey(browser, other.key);
  /** Pictures the browser could not draw. */
  const torn = () => app.locator('main img, dialog img').evaluateAll(all => (all as HTMLImageElement[]).filter(img => img.src !== '' && img.complete && img.naturalWidth === 0).map(img => img.dataset.testid));
  await app.goto('/generations');
  await expect(app.getByTestId(`gen-row-${id}`)).toContainText('a kite');
  await expect(app.getByTestId(`gen-row-${id}`).locator('td').first()).toHaveText('▶private');
  await app.getByTestId(`gen-expand-${id}`).click();
  await expect(app.getByTestId(`gen-detail-${id}`)).toContainText('belongs to another key');
  await app.waitForLoadState('networkidle');
  expect(await torn()).toEqual([]);
  await app.goto(`/logs?log=${id}`);
  await expect(app.getByTestId('trace-panel')).toContainText('belongs to another key');
  await app.waitForLoadState('networkidle');
  expect(await torn()).toEqual([]);
  await app.context().close();

  // For the key that made it, and for a person, the picture is there.
  const own = await withApiKey(browser, maker.key);
  for (const p of [own, page]) {
    await p.goto('/generations');
    await p.getByTestId(`gen-expand-${id}`).click();
    await expect.poll(() => p.getByTestId(`gen-media-${id}`).evaluate((el: HTMLImageElement) => el.complete && el.naturalWidth > 0)).toBe(true);
  }
  await own.context().close();
});
