import { test, expect, type Page } from '@playwright/test';
import { MASTER_KEY, newMember, newOwner, withApiKey, type Owner } from './support';

// What the lists show (playwright.multitenant.config.ts): the dates asked for,
// every log openable, who acted, whose requests they are, and files that are
// private or gone.

const image = (owner: Owner, prompt = 'a cup') => owner.call<{ id: string }>('POST', '/v1/images/generations', { model: 'mock/image-gen', prompt });
/** `YYYY-MM-DD`, `days` from today in UTC. */
const day = (days: number) => new Date(Date.now() + days * 86_400_000).toISOString().slice(0, 10);

test('Logs and Audit show only the dates asked for', async ({ page }) => {
  const owner = await newOwner(page, 'Dates Co');
  const made = await image(owner);
  await owner.call('POST', '/v1/keys', { name: 'k', scopes: 'generate' });
  await page.goto('/logs');
  await expect(page.getByTestId(`logs-row-${made.id}`)).toBeVisible();
  await page.getByTestId('logs-filter-from').fill(day(-9));
  await page.getByTestId('logs-filter-to').fill(day(-7));
  await page.getByTestId('logs-filter-apply').click();
  await expect(page.getByTestId('logs-empty')).toBeVisible();
  await page.getByTestId('logs-filter-from').fill(day(-1));
  await page.getByTestId('logs-filter-to').fill(day(1));
  await page.getByTestId('logs-filter-apply').click();
  await expect(page.getByTestId(`logs-row-${made.id}`)).toBeVisible();

  await page.goto('/audit');
  const created = page.locator('[data-testid^="audit-row-"]').filter({ hasText: 'key.create' });
  await expect(created).toHaveCount(1);
  await page.getByTestId('audit-filter-from').fill(day(-9));
  await page.getByTestId('audit-filter-to').fill(day(-7));
  await page.getByTestId('audit-filter-to-time').fill('10:00');
  const asked = page.waitForRequest(r => new URL(r.url()).pathname === '/v1/audit' && r.url().includes('from='));
  await page.getByTestId('audit-filter-apply').click();
  // The fields are local time, so what is asked for names the zone.
  expect(new URL((await asked).url()).searchParams.get('from')).toBe(new Date(`${day(-9)}T00:00`).toISOString());
  await expect(created).toHaveCount(0);
  await expect(page.getByTestId('audit-empty')).toContainText('No entries match');
});

test('every status and any action can be asked for', async ({ page }) => {
  const owner = await newOwner(page, 'Asked Co');
  await owner.call('POST', '/v1/keys', { name: 'k', scopes: 'generate' });
  await owner.call('PUT', `/v1/orgs/${owner.org}/limits`, { max_budget_usd: 5 });
  const actions = async () => (await owner.call<{ data: Array<{ action: string }> }>('GET', '/v1/audit')).data.map(e => e.action);
  // An entry is written just after the answer it is about.
  await expect.poll(async () => (await actions()).some(a => !a.startsWith('key.'))).toBe(true);
  const other = (await actions()).find(a => !a.startsWith('key.'))!;

  await page.goto('/logs');
  await expect(page.getByTestId('logs-filter-status').locator('option')).toHaveText(['All', 'completed', 'failed', 'pending', 'cancelled']);
  await page.goto('/audit');
  const shown = page.locator('[data-testid^="audit-row-"] td:nth-child(3) code');
  await expect(shown.filter({ hasText: 'key.create' })).toHaveCount(1);
  await page.getByTestId('audit-filter-action').fill(other);
  await page.getByTestId('audit-filter-apply').click();
  await expect(shown.filter({ hasText: 'key.create' })).toHaveCount(0);
  expect([...new Set(await shown.allInnerTexts())]).toEqual([other]);
});

test('an export asks for what the filters let through, where one acts, and says when the file is not every row', async ({ page }) => {
  const owner = await newOwner(page, 'Export All Co');
  const asked: string[] = [];
  await page.route(u => u.searchParams.get('format') === 'csv', async route => {
    const headers = await route.request().allHeaders();
    const { pathname, search } = new URL(route.request().url());
    asked.push([pathname + search, headers['x-litegen-org-id'], headers['x-litegen-app-id']].join(' '));
    return route.fulfill({ contentType: 'text/csv', headers: { 'x-litegen-truncated': '10000 of 12345' }, body: 'id\n' });
  });
  for (const [list, filter] of [['logs', 'status=failed'], ['audit', 'action=key.create']]) {
    await page.goto(`/${list}?${filter}`);
    const file = page.waitForEvent('download');
    await page.getByTestId(`${list}-export-csv`).click();
    expect((await file).suggestedFilename()).toMatch(new RegExp(`^${list}-\\d{8}\\.csv$`));
    await expect(page.getByTestId(`${list}-export-cut`)).toContainText('the newest 10000 of 12345 rows');
  }
  expect(asked).toEqual([`/v1/logs?format=csv&status=failed ${owner.org} ${owner.app}`, `/v1/audit?format=csv&action=key.create ${owner.org} ${owner.app}`]);
});

test('a log far down the list opens to its own request', async ({ page }) => {
  const owner = await newOwner(page, 'Deep Co');
  const made = await image(owner, 'the oldest request');
  const { data: [row] } = await owner.call<{ data: Array<Record<string, unknown>> }>('GET', '/v1/logs');
  // The server clamps a page to 200 rows: the panel must not go looking for its own.
  await page.route(u => u.pathname === '/v1/logs', async route => {
    const asked = Number(new URL(route.request().url()).searchParams.get('per_page') ?? 50);
    if (asked > 25) return route.fulfill({ json: { data: [], total: 900, page: 1, per_page: 200, total_pages: 5 } });
    return route.fulfill({ json: { data: [row], total: 900, page: 9, per_page: 25, total_pages: 36 } });
  });
  await page.goto('/logs');
  await page.getByTestId(`logs-row-${made.id}`).click();
  await page.getByTestId('trace-tab-prompt').click();
  await expect(page.getByTestId('trace-prompt-text')).toHaveText('the oldest request');
  await page.getByTestId('trace-tab-response').click();
  await expect(page.getByTestId('trace-response-json')).toContainText(made.id);
  await expect(page.getByText('Log not found')).toHaveCount(0);
});

test("a Member sees their own Playground work, and is told whose it is", async ({ page, browser }) => {
  const owner = await newOwner(page, 'Own Co');
  const theirs = await image(owner, 'the owner’s');
  const member = await newMember(browser, owner, 'member');
  try {
    const mine = await member.call<{ id: string }>('POST', '/v1/images/generations', { model: 'mock/image-gen', prompt: 'mine' });
    await member.page.goto('/generations');
    await expect(member.page.getByTestId(`gen-row-${mine.id}`)).toBeVisible();
    await expect(member.page.getByTestId(`gen-row-${theirs.id}`)).toHaveCount(0);
    await expect(member.page.getByTestId('own-only-note')).toContainText('your own');
    await member.page.getByRole('link', { name: 'Logs' }).click();
    await expect(member.page.getByTestId(`logs-row-${mine.id}`)).toBeVisible();
    await expect(member.page.getByTestId(`logs-row-${theirs.id}`)).toHaveCount(0);
  } finally {
    await member.close();
  }
  await page.goto('/generations');
  await expect(page.getByTestId('own-only-note'), 'an Owner sees everyone’s').toHaveCount(0);
});

test('what is typed right after Clear stays, however slow the list is to follow', async ({ page }) => {
  await newOwner(page, 'Quick Hands Co');
  await page.goto('/generations?tag=autumn');
  const tag = page.getByTestId('gen-filter-tag');
  await expect(tag).toHaveValue('autumn');
  // In one breath: the page has not drawn itself by the new address yet.
  await page.evaluate(() => {
    const at = (id: string) => document.querySelector<HTMLElement>(`[data-testid="${id}"]`)!;
    at('gen-filter-clear').click();
    const field = at('gen-filter-tag') as HTMLInputElement;
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(field, 'spring');
    field.dispatchEvent(new Event('input', { bubbles: true }));
  });
  await expect(page).toHaveURL(/\/generations$/);
  await expect(tag).toHaveValue('spring');
  await page.getByTestId('gen-filter-apply').click();
  await expect(page).toHaveURL(/\/generations\?tag=spring$/);
  await expect(page.locator('.empty')).toContainText('No generations match these filters');
  // Back, and the field follows the address again.
  await page.goBack();
  await expect(tag).toHaveValue('');
});

test('a private app’s results show on Generations, and open and download', async ({ page }) => {
  const owner = await newOwner(page, 'Private Co');
  await owner.call('PUT', `/v1/apps/${owner.app}/access`, { mode: 'private' });
  // Not the person's oldest organization: a file asked for without naming this one is a 404.
  const second = await owner.call<{ id: string }>('POST', '/v1/orgs', { name: 'Private Two' });
  const [app] = await owner.call<Array<{ id: string }>>('GET', `/v1/orgs/${second.id}/apps`);
  const there = { 'x-litegen-org-id': second.id, 'x-litegen-app-id': app.id };
  await owner.call('PUT', `/v1/apps/${app.id}/access`, { mode: 'private' });
  const made = await owner.call<{ id: string }>('POST', '/v1/images/generations', { model: 'mock/visual-image-gen', prompt: 'a kept picture' }, there);
  await page.goto('/generations');
  await page.getByTestId('org-switcher').selectOption(second.id);
  const loaded = (el: HTMLImageElement) => el.complete && el.naturalWidth > 0;
  await expect.poll(() => page.getByTestId(`gen-thumb-${made.id}`).evaluate(loaded)).toBe(true);
  await page.getByTestId(`gen-expand-${made.id}`).click();
  await expect.poll(() => page.getByTestId(`gen-media-${made.id}`).evaluate(loaded)).toBe(true);
});

/**
 * Generations of an application that signs its links, with a picture, a clip and a mesh, while a job runs: the list is
 * read again every few seconds (`reads`), and has new links each time.
 */
async function signedResults(page: Page, org: string) {
  const owner = await newOwner(page, org);
  await owner.call('PUT', `/v1/apps/${owner.app}/access`, { mode: 'signed', signed_links: 'litegen' });
  const make = async (route: 'images' | 'videos' | 'models3d', model: string) => (await owner.call<{ id: string }>('POST', `/v1/${route}/generations`, { model, prompt: 'a kite' })).id;
  const picture = await make('images', 'mock/visual-image-gen');
  const clip = await make('videos', 'mock/visual-video-gen'); // a GIF, which its link does not say: tried as a video, then as an image
  const mesh = await make('models3d', 'mock/mesh-3d');
  for (const job of [`videos/${clip}`, `models3d/${mesh}`]) {
    await expect.poll(async () => (await owner.call<{ status: string }>('GET', `/v1/${job}`)).status, { timeout: 20_000 }).toBe('completed');
  }
  const running = await make('videos', 'mock/held-video');
  await page.goto('/generations');
  return {
    picture, clip, mesh,
    reads: async (n: number) => { for (let i = 0; i < n; i++) await page.waitForResponse(r => new URL(r.url()).pathname === '/v1/generations'); },
    open: async () => { for (const id of [picture, clip, mesh]) await page.getByTestId(`gen-expand-${id}`).click(); },
    shown: async () => {
      const loaded = (el: Element) => el instanceof HTMLImageElement && el.complete && el.naturalWidth > 0;
      for (const id of [picture, clip]) await expect.poll(() => page.getByTestId(`gen-media-${id}`).evaluate(loaded), { timeout: 30_000 }).toBe(true);
      // The viewer takes the place of what stands there while it loads, maybe during the scroll.
      await expect(() => page.getByTestId(`gen-media-${mesh}`).scrollIntoViewIfNeeded({ timeout: 5_000 })).toPass();
      await expect(page.getByTestId(`gen-media-${mesh}`)).toHaveAttribute('data-state', 'loaded', { timeout: 60_000 });
    },
    stop: () => owner.call('PATCH', `/v1/generations/${running}`, { status: 'cancelled' }),
  };
}

test('an open picture, clip or mesh does not start over while a job runs', async ({ page }) => {
  const { mesh, reads, open, shown, stop } = await signedResults(page, 'Signed Co');
  await open();
  await shown();
  await page.waitForLoadState('networkidle');

  // What one presses: a download in the list of files, and a thumbnail.
  const pressed = [page.getByTestId(`gen-media-${mesh}-asset-0-download`), page.getByTestId(`gen-media-${mesh}-thumb-0`)];
  const links = await Promise.all(pressed.map(p => p.getAttribute('href')));
  const drawn = page.locator('[data-testid^="gen-detail-"]').locator('img, video, canvas, a');
  const count = await drawn.evaluateAll(els => els.map(el => el.setAttribute('data-from-the-start', '')).length);
  const files: string[] = [];
  page.on('request', r => { if (r.url().includes('signature=')) files.push(r.url()); });
  await reads(3);
  await expect(page.locator('[data-from-the-start]'), 'none was drawn anew').toHaveCount(count);
  await expect(page.getByTestId(`gen-media-${mesh}`)).toHaveAttribute('data-state', 'loaded');
  expect(files, 'and no file fetched again').toEqual([]);
  for (const [i, p] of pressed.entries()) expect(await p.getAttribute('href'), 'a link to press is the newest').not.toBe(links[i]);
  await stop();
});

test('a picture, a clip or a mesh whose link has expired by the time it is asked for is shown by a newer one', async ({ page }) => {
  const { picture, clip, mesh, reads, open, shown, stop } = await signedResults(page, 'Expired Co');
  await reads(1); // other links than the small pictures'
  const links = { [picture]: new Set<string>(), [clip]: new Set<string>(), [mesh]: new Set<string>() };
  await page.route(/\/assets\/0\/signed\?/, async route => {
    const link = route.request().url();
    const asked = Object.entries(links).find(([id]) => link.includes(id))![1].add(link);
    if (link !== [...asked][0]) return route.continue();
    await reads(2);
    await route.fulfill({ status: 403 }).catch(() => { /* asked twice, and one taken back */ });
  });
  await open();
  await shown();
  expect(Object.values(links).map(asked => asked.size), 'the first link of each, then a newer one').toEqual([2, 2, 2]);
  await stop();
});

test('a generation whose files were deleted says so, and asks for none of them', async ({ page }) => {
  const owner = await newOwner(page, 'Gone Co');
  const made = await image(owner);
  await owner.call('DELETE', `/v1/generations/${made.id}`);
  const failed: string[] = [];
  page.on('response', r => { if (r.status() >= 400) failed.push(`${r.status()} ${r.url()}`); });
  await page.goto('/generations');
  await expect(page.getByTestId(`gen-files-deleted-${made.id}`)).toContainText('deleted');
  await page.getByTestId(`gen-expand-${made.id}`).click();
  await expect(page.getByTestId(`gen-detail-${made.id}`)).toContainText('files were deleted');
  await expect(page.getByTestId(`gen-detail-${made.id}`).locator('img')).toHaveCount(0);
  await page.waitForLoadState('networkidle');
  expect(failed).toEqual([]);
});

test('a file that could not be deleted is said, not called deleted: from the list and from the trace', async ({ page }) => {
  const owner = await newOwner(page, 'Left Co');
  const [one, two] = [await image(owner, 'one'), await image(owner, 'two')];
  // As after the application has moved to another bucket: a file is still in the old one.
  await page.route(u => /^\/v1\/generations\/[^/]+$/.test(u.pathname), async route => {
    if (route.request().method() !== 'DELETE') return route.fallback();
    const response = await route.fetch();
    await route.fulfill({ response, json: { ...((await response.json()) as object), files_left: 1 } });
  });
  await page.goto('/generations');
  await page.getByTestId(`gen-expand-${one.id}`).click();
  await page.getByTestId(`gen-delete-files-${one.id}`).click();
  await page.getByTestId('confirm-ok').click();
  await expect(page.getByTestId('gen-action-error')).toContainText('1 file could not be deleted');
  await expect(page.getByTestId(`gen-files-deleted-${one.id}`), 'the rest is gone, and the list says so').toBeVisible();
  await page.goto(`/logs?log=${two.id}`);
  await page.getByTestId('trace-delete-files').click();
  await page.getByTestId('confirm-ok').click();
  await expect(page.getByTestId('trace-delete-error')).toContainText('1 file could not be deleted');
  await expect(page.getByTestId('trace-panel'), 'the request went with the rest').toContainText('Nothing is kept');
});

test('the audit detail names the person who acted', async ({ page }) => {
  const owner = await newOwner(page, 'Actor Co');
  await owner.call('POST', '/v1/keys', { name: 'made by a person', scopes: 'generate' });
  await page.goto('/audit');
  const row = page.locator('[data-testid^="audit-row-"]').filter({ hasText: 'key.create' });
  await row.click();
  const id = (await row.getAttribute('data-testid'))!.replace('audit-row-', '');
  await expect(page.getByTestId(`audit-detail-${id}`)).toContainText(owner.email);
  await expect(page.getByTestId(`audit-detail-${id}`)).not.toContainText('master key');

});

test('what is too large for a list is read with its one row', async ({ page, browser }) => {
  const owner = await newOwner(page, 'Large Co');
  // Every model but one, as Providers sends them: more than a row of a list has.
  const all = (await owner.call<{ data: Array<{ id: string }> }>('GET', '/v1/models')).data.map(m => m.id);
  await owner.call('PUT', `/v1/orgs/${owner.org}/allowed-models`, { mode: 'select', models: all.slice(1) });
  await page.goto('/audit');
  const row = page.locator('[data-testid^="audit-row-"]').filter({ hasText: 'org.allowed_models.update' });
  await expect(row).toContainText('large: open to see');
  await row.click();
  await expect(page.locator('[data-testid^="audit-detail-"]')).toContainText(all.at(-1)!);
  // The gateway's operator reads any organization's log, by its id.
  const operator = await withApiKey(browser, MASTER_KEY);
  await operator.goto('/audit');
  await operator.getByTestId('audit-filter-org_id').selectOption(owner.org);
  await operator.getByTestId('audit-filter-apply').click();
  await operator.locator('[data-testid^="audit-row-"]').filter({ hasText: 'org.allowed_models.update' }).click();
  await expect(operator.locator('[data-testid^="audit-detail-"]')).toContainText(all.at(-1)!);
  await operator.context().close();

  // So does a request, whose row a long prompt of its own cuts short.
  const made = await owner.call<{ id: string }>('POST', '/v1/images/generations', { model: all.find(id => id === 'mock/image-gen'), prompt: 'a cup', metadata: { order: 'A-7' } });
  await page.route(u => ['/v1/logs', '/v1/generations'].includes(u.pathname), async route => {
    const response = await route.fetch();
    const list = await response.json() as { data: Array<Record<string, unknown>> };
    await route.fulfill({ response, json: { ...list, data: list.data.map(r => ({ ...r, metadata: undefined, left_out: ['metadata'] })) } });
  });
  await page.goto('/generations');
  await page.getByTestId(`gen-expand-${made.id}`).click();
  await expect(page.getByTestId(`gen-detail-${made.id}`)).toContainText('A-7');
  await page.goto(`/logs?log=${made.id}`);
  await page.getByTestId('trace-tab-response').click();
  await expect(page.getByTestId('trace-response-json')).toContainText('A-7');
});

test('a running job goes on in its open detail, also when its row is cut short', async ({ page }) => {
  const owner = await newOwner(page, 'Goes On Co');
  const made = await image(owner);
  const row = await owner.call<Record<string, unknown>>('GET', `/v1/generations/${made.id}`);
  // As a slow vendor has it: a little further at every look.
  let progress = 0;
  await page.route(u => u.pathname === '/v1/generations', async route => {
    const cut = { ...row, status: 'processing', progress: progress += 7, metadata: undefined, left_out: ['metadata'] };
    await route.fulfill({ json: { data: [cut], total: 1, page: 1, per_page: 25, total_pages: 1 } });
  });
  await page.route(u => u.pathname === `/v1/generations/${made.id}`, route => route.fulfill({ json: { ...row, status: 'processing', progress } }));
  await page.goto('/generations');
  await page.getByTestId(`gen-expand-${made.id}`).click();
  const detail = page.getByTestId(`gen-detail-${made.id}`);
  await expect(detail).toContainText('"progress": 7');
  await expect(detail).toContainText('"progress": 21', { timeout: 15_000 });
});

test('rows open from the keyboard, and the panel is a dialog that Escape closes', async ({ page }) => {
  const owner = await newOwner(page, 'Keys Only Co');
  const made = await image(owner);
  const press = async (target: ReturnType<Page['locator']>) => { await target.focus(); await page.keyboard.press('Enter'); };
  await page.goto('/logs');
  await press(page.getByTestId(`logs-open-${made.id}`));
  await expect(page.getByRole('dialog')).toContainText(made.id);
  await page.keyboard.press('Escape');
  await expect(page.getByTestId('trace-panel')).toHaveCount(0);
  await expect(page.getByTestId(`logs-open-${made.id}`)).toBeFocused();
  await page.goto('/generations');
  await press(page.getByTestId(`gen-expand-${made.id}`));
  await expect(page.getByTestId(`gen-detail-${made.id}`)).toBeVisible();
  await page.goto('/models');
  await press(page.getByTestId('model-open-mock/image-gen'));
  await expect(page.getByRole('dialog')).toContainText('mock/image-gen');
});
