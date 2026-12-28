import { test, expect } from '@playwright/test';
import { dialog, doubleClick, newOwner, press, sent } from './support';

// A double click is one press (playwright.multitenant.config.ts): its second half does nothing to what the first one has
// brought under the pointer, a panel, a question, another button. What one presses again and again counts every press.

const CUP = { model: 'mock/image-gen', prompt: 'a cup' };

test('a double click on what opens leaves it open, beside the page or in its place', async ({ page }) => {
  const owner = await newOwner(page, 'Twice Co');
  const made = await owner.call<{ id: string }>('POST', '/v1/images/generations', CUP);
  const key = await owner.call<{ id: string }>('POST', '/v1/keys', { name: 'iOS app', scopes: 'generate' });
  for (const [path, row, opened] of [
    ['/logs', `logs-open-${made.id}`, 'trace-panel'],
    ['/keys', `key-open-${key.id}`, 'key-panel'],
    ['/models', 'model-open-mock/image-gen', 'model-detail-panel'],
    ['/generations', `gen-expand-${made.id}`, `gen-detail-${made.id}`],
    ['/providers', 'provider-toggle-mock', 'provider-model-open-mock/image-gen'],
  ]) {
    await page.goto(path);
    await doubleClick(page, page.getByTestId(row));
    await page.waitForTimeout(300);
    await expect(page.getByTestId(opened), path).toBeVisible();
  }
  await page.goto('/audit');
  await doubleClick(page, page.locator('[data-testid^="audit-row-"]').filter({ hasText: 'key.create' }).getByRole('button'));
  await page.waitForTimeout(300);
  await expect(page.locator('[data-testid^="audit-detail-"]')).toBeVisible();

  // Another press, later, folds it again.
  await page.goto('/generations');
  const row = page.getByTestId(`gen-expand-${made.id}`);
  await row.click();
  await expect(page.getByTestId(`gen-detail-${made.id}`)).toBeVisible();
  await row.click();
  await expect(page.getByTestId(`gen-detail-${made.id}`)).toHaveCount(0);
});

test('the second half of a double click answers no question, blocks no key and follows no link', async ({ page }) => {
  const owner = await newOwner(page, 'Half A Press Co');
  const made = await owner.call<{ id: string }>('POST', '/v1/images/generations', CUP);
  const { id } = await owner.call<{ id: string }>('POST', '/v1/keys', { name: 'iOS app', scopes: 'generate' });
  const changes = sent(page, ['POST', 'DELETE'], /^\/v1\/(keys|generations)\//);
  await page.goto('/keys');
  // The row stands where the panel then has its buttons, on a phone or in the right half of a window.
  await press(page, page.getByTestId(`key-open-${id}`));
  await expect(page.getByTestId('key-panel')).toBeVisible();
  await press(page, page.getByTestId(`key-block-${id}`), 2);
  await press(page, page.getByTestId('key-audit-link'), 2);
  await page.waitForTimeout(300);
  await expect(page.getByTestId('key-panel-status')).toHaveText('active');
  await expect(page).toHaveURL(/\/keys\?key=/);
  expect(changes).toEqual([]);

  // Pressed for itself it does it at once; and Unblock, which then stands there, is another button.
  await press(page, page.getByTestId(`key-block-${id}`));
  await expect(page.getByTestId('key-panel-status')).toHaveText('blocked');
  await press(page, page.getByTestId(`key-unblock-${id}`), 2);
  await page.waitForTimeout(300);
  await expect(page.getByTestId('key-panel-status')).toHaveText('blocked');
  // A computer that is set to wait long for a second press still counts one that comes later as the second. It is one of its own.
  await page.waitForTimeout(1100);
  await press(page, page.getByTestId(`key-unblock-${id}`), 3);
  await expect(page.getByTestId('key-panel-status')).toHaveText('active');

  await page.goto('/generations');
  await page.getByTestId(`gen-expand-${made.id}`).click();
  await press(page, page.getByTestId(`gen-delete-files-${made.id}`));
  await expect(dialog(page)).toBeVisible();
  await press(page, page.getByTestId('confirm-ok'), 2);
  await page.waitForTimeout(300);
  await expect(dialog(page), 'it still asks').toBeVisible();
  await expect(page.getByTestId(`gen-files-deleted-${made.id}`)).toHaveCount(0);
  await press(page, page.getByTestId('confirm-ok'));
  await expect(page.getByTestId(`gen-files-deleted-${made.id}`)).toBeVisible();
});

test('what one presses again and again counts every press, and a word is still selected by two', async ({ page }) => {
  await newOwner(page, 'Quick Fingers Co');
  await page.route(u => u.pathname === '/v1/audit', route => {
    const at = Number(new URL(route.request().url()).searchParams.get('page') ?? 1);
    const entry = { id: `e${at}`, action: 'key.create', actor_label: 'system', target_type: 'api_key', target_id: `k${at}`, created_at: '2026-12-01T10:00:00Z' };
    return route.fulfill({ json: { data: [entry], total: 9, page: at, per_page: 1, total_pages: 9 } });
  });
  await page.goto('/audit');
  const next = page.getByTestId('audit-next');
  for (const nth of [1, 2, 3]) {
    await press(page, next, nth);
    await page.waitForTimeout(120);
  }
  await expect(page.getByTestId('audit-info')).toContainText('Page 4 of 9');

  await page.goto('/models');
  const price = page.locator('th', { hasText: 'Price' });
  await press(page, price.getByRole('button'));
  await press(page, price.getByRole('button'), 2);
  await expect(price, 'the lowest first, then the highest').toHaveAttribute('aria-sort', 'descending');

  const name = page.getByTestId('models-filter-text');
  await name.fill('lighthouse');
  await name.dblclick();
  await page.keyboard.type('image-gen');
  await expect(name, 'typed over the word').toHaveValue('image-gen');
});
