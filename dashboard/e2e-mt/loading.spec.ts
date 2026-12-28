import { test, expect } from '@playwright/test';
import { newOwner, rand } from './support';

// Each page's code comes when somebody opens it. A tab left open across a deploy
// asks for a file that is gone, and a page may break: neither leaves the screen blank.

/** The file of the API keys page, as the dev server names it. */
const KEYS = /\/src\/pages\/Keys\.tsx/;

test('a page whose file a deploy has replaced is loaded anew, on the address that was chosen', async ({ page }) => {
  await newOwner(page, `Deploy ${rand()}`);
  await page.goto('/');
  let gone = true;
  await page.route(KEYS, route => (gone ? route.fulfill({ status: 200, contentType: 'text/html', body: '<!doctype html>' }) : route.fallback()));
  // The document itself is asked for again, not only the address changed, and it names the files that are there now. Set here and not after
  // the click: the page may ask for its file before a test that waits for the document goes on.
  page.on('request', r => {
    if (r.isNavigationRequest() && new URL(r.url()).pathname === '/keys') gone = false;
  });
  await page.getByRole('link', { name: 'API keys' }).click();
  await expect.poll(() => gone, { message: 'the document is asked for again' }).toBe(false);
  await expect(page.getByRole('heading', { name: 'API keys' })).toBeVisible();
  await expect(page.getByTestId('page-failed')).toHaveCount(0);
});

test('a page that cannot be loaded says so, and the others stay reachable', async ({ page }) => {
  await newOwner(page, `Missing ${rand()}`);
  await page.goto('/');
  await page.route(KEYS, route => route.fulfill({ status: 200, contentType: 'text/html', body: '<!doctype html>' }));
  await page.getByRole('link', { name: 'API keys' }).click();
  await expect(page.getByTestId('page-failed')).toBeVisible();
  await page.getByRole('link', { name: 'Models' }).click();
  await expect(page.getByRole('heading', { name: 'Models', exact: true })).toBeVisible();
  await expect(page.getByTestId('page-failed')).toHaveCount(0);
});

test('a page that breaks while it draws leaves the menu standing', async ({ page }) => {
  await newOwner(page, `Broken ${rand()}`);
  // An answer no server gives, which the page can't draw.
  await page.route(u => u.pathname === '/v1/keys', route => route.fulfill({ json: [{ id: 'k', name: { not: 'a text' }, scopes: 'read', prefix: 'sk', created_at: '2026-01-01T00:00:00Z', is_active: true }] }));
  await page.goto('/keys');
  await expect(page.getByTestId('page-failed')).toBeVisible();
  await page.getByRole('link', { name: 'Models' }).click();
  await expect(page.getByRole('heading', { name: 'Models', exact: true })).toBeVisible();
});

test('a sign-in fetches none of the pages behind it', async ({ page }) => {
  const files: string[] = [];
  page.on('request', r => files.push(new URL(r.url()).pathname));
  await page.goto('/login');
  await expect(page.getByTestId('login-submit')).toBeVisible();
  expect(files.filter(f => /\/src\/pages\/(Overview|Playground|Gateway)\.tsx/.test(f))).toEqual([]);
});
