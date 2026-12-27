import { test, expect, type Page } from '@playwright/test';
import { newMember, newOwner, withApiKey, MASTER_KEY } from './support';

// What stands around every page (playwright.multitenant.config.ts): the menu, the
// bar with who is signed in, the page's name, and all of it without a mouse.

const focused = (page: Page) => page.evaluate(() => {
  const el = document.activeElement;
  return el?.getAttribute('data-testid') ?? el?.id ?? el?.tagName ?? '';
});

test('the keyboard has a way past the menu, and a chosen page has the keyboard', async ({ page }) => {
  await newOwner(page, 'Keyboard Co');
  await page.goto('/logs');
  await expect(page.getByRole('heading', { name: 'Logs' })).toBeVisible();
  await page.keyboard.press('Tab');
  const skip = page.getByRole('link', { name: 'Skip to the page' });
  await expect(skip).toBeFocused();
  await expect(skip, 'seen by whoever tabs onto it').toBeInViewport();
  await page.keyboard.press('Enter');
  await expect(page.getByRole('main')).toBeFocused();
  await expect(page, 'the address stays the page’s').toHaveURL(/\/logs$/);
  await page.keyboard.press('Tab');
  expect(await page.evaluate(() => !!document.activeElement?.closest('main')), 'the first stop is on the page').toBe(true);

  // Chosen in the menu, from the keyboard: the next stop is on that page, not the menu's next entry.
  await page.getByRole('link', { name: 'API Keys' }).focus();
  await page.keyboard.press('Enter');
  await expect(page.getByRole('heading', { name: 'API Keys' })).toBeVisible();
  await expect(page.getByRole('main')).toBeFocused();
});

test('a page opens at its top, however far down the one before was read', async ({ page }) => {
  await newOwner(page, 'Scroll Co');
  // Lower than either page, as a window beside another is.
  await page.setViewportSize({ width: 1280, height: 420 });
  await page.goto('/providers');
  await expect(page.getByTestId('provider-toggle-fal')).toBeVisible();
  await page.evaluate(() => window.scrollTo(0, 900));
  await expect.poll(() => page.evaluate(() => window.scrollY)).toBeGreaterThan(300);
  await page.getByRole('link', { name: 'Organization', exact: true }).click();
  await expect(page.getByTestId('storage-card').or(page.getByTestId('access-card')).first()).toBeAttached();
  expect(await page.evaluate(() => window.scrollY)).toBe(0);
  await expect(page.getByRole('heading', { name: 'Organization', exact: true })).toBeInViewport();
});

test('every page has a title of its own', async ({ page }) => {
  await page.goto('/login');
  await expect(page).toHaveTitle('Sign in - LiteGen');
  await newOwner(page, 'Titles Co');
  await page.goto('/');
  const links = page.locator('.nav-list a');
  await expect(links.first()).toBeVisible();
  const seen = new Set<string>();
  for (const link of await links.all()) {
    await link.click();
    await expect(page).toHaveTitle(`${(await link.innerText()).trim()} - LiteGen`);
    seen.add(await page.title());
  }
  expect(seen.size, 'no two alike').toBe(await links.count());
  await page.goto('/account');
  await expect(page).toHaveTitle('Account - LiteGen');
  await page.goto('/no-such-page');
  await expect(page).toHaveTitle('LiteGen');
});

test('the menu of whoever is signed in opens, closes and gives the keyboard back', async ({ page }) => {
  await newOwner(page, 'Menu Co');
  await page.goto('/models');
  const toggle = page.getByTestId('user-menu-toggle');
  await toggle.focus();
  await page.keyboard.press('Enter');
  await expect(toggle).toHaveAttribute('aria-expanded', 'true');
  await expect(toggle, 'it holds a link and a button, no menu with arrow keys').not.toHaveAttribute('aria-haspopup');
  await page.keyboard.press('Tab');
  await expect(page.getByTestId('user-menu-account')).toBeFocused();
  await page.keyboard.press('Escape');
  await expect(page.getByTestId('user-menu-account')).toHaveCount(0);
  await expect(toggle).toBeFocused();

  await page.keyboard.press('Enter');
  await page.keyboard.press('Tab');
  await page.keyboard.press('Tab');
  await expect(page.getByTestId('user-menu-signout')).toBeFocused();
  await page.keyboard.press('Tab');
  await expect(page.getByTestId('user-menu-signout'), 'left behind, it is closed').toHaveCount(0);
  expect(await focused(page)).not.toBe('BODY');
});

test('the bar names what the pages act in, and offers a choice only where there is one', async ({ page, browser }) => {
  const owner = await newOwner(page, 'One Co');
  await page.goto('/models');
  const bar = page.locator('.user-bar');
  await expect(bar).toContainText('Organization One Co');
  await expect(bar).toContainText('Application Default');
  await expect(bar.locator('select')).toHaveCount(0);
  await owner.call('POST', `/v1/orgs/${owner.org}/apps`, { name: 'Second app' });
  await page.reload();
  await expect(bar.locator('select')).toHaveCount(1);
  await expect(bar.getByRole('combobox', { name: 'Application' }).locator('option')).toHaveText(['Default', 'Second app']);
  await expect(bar).toContainText('Organization One Co');

  // A key acts where it was made: that is named too, and nothing is to choose.
  const { key } = await owner.call<{ key: string }>('POST', '/v1/keys', { name: 'Web app', scopes: 'read' });
  const p = await withApiKey(browser, key);
  await p.goto('/models');
  await expect(p.locator('.user-bar')).toContainText('Organization One Co');
  await expect(p.locator('.user-bar')).toContainText('Application Default');
  await expect(p.locator('.user-bar select')).toHaveCount(0);
  await p.context().close();
  const operator = await withApiKey(browser, MASTER_KEY);
  await operator.goto('/models');
  await expect(operator.getByTestId('auth-status')).toContainText('admin key');
  await expect(operator.locator('.user-bar'), 'a hosted gateway’s operator acts in none').not.toContainText('Organization');
  await operator.context().close();
});

test('what is written can be read: buttons and badges have the contrast for it', async ({ page, browser }) => {
  const owner = await newOwner(page, 'Contrast Co');
  const viewer = await newMember(browser, owner, 'viewer');
  await viewer.close();
  await page.goto('/members');
  await expect(page.getByTestId('members-invite-btn')).toBeVisible();
  const ratios = await page.evaluate(() => {
    const light = (rgb: number[]) => {
      const [r, g, b] = rgb.map(v => v / 255).map(v => (v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
      return 0.2126 * r + 0.7152 * g + 0.0722 * b;
    };
    const colors = (css: string) => [...css.matchAll(/rgba?\((\d+), (\d+), (\d+)/g)].map(m => m.slice(1, 4).map(Number));
    const box = document.querySelector('main')!.appendChild(document.createElement('div'));
    const found: Record<string, number> = {};
    for (const name of [
      'btn btn-primary', 'btn btn-secondary', 'btn btn-danger-solid', 'badge failed', 'badge healthy', 'badge pending', 'badge image', 'badge video', 'status-badge failed', 'status-badge cancelled',
      'role-badge owner', 'role-badge admin', 'role-badge member', 'role-badge viewer', 'key-chip', 'alert alert-error', 'alert alert-success', 'notice notice-bad',
    ]) {
      const el = box.appendChild(document.createElement('span'));
      el.className = name;
      const { color, backgroundColor, backgroundImage } = getComputedStyle(el);
      const text = light(colors(color)[0]);
      // Of a gradient, each end.
      const behind = (backgroundImage === 'none' ? colors(backgroundColor) : colors(backgroundImage)).map(light);
      found[name] = Math.min(...behind.map(b => (Math.max(b, text) + 0.05) / (Math.min(b, text) + 0.05)));
    }
    box.remove();
    return found;
  });
  expect(Object.keys(ratios).length).toBe(18);
  expect(Object.entries(ratios).filter(([, ratio]) => !(ratio >= 4.5)), 'WCAG’s 4.5 to 1 for text of this size').toEqual([]);
});

test('a confirmation and a toast are set in the page’s own type', async ({ page }) => {
  await newOwner(page, 'Type Co');
  await page.goto('/organization');
  const family = (selector: string) => page.locator(selector).first().evaluate(el => getComputedStyle(el).fontFamily);
  const ours = await family('.page-title');
  await page.getByTestId('org-delete').click();
  for (const part of ['.modal-title', '.modal-text', '[data-testid="confirm-typed"]', '[data-testid="confirm-ok"]']) expect(await family(part), part).toBe(ours);
  await page.getByTestId('confirm-cancel').click();
  await page.getByTestId('org-name-input').fill('Type and Co');
  await page.getByTestId('org-name-save').click();
  await expect(page.getByTestId('toast-info')).toBeVisible();
  expect(await family('[data-testid="toast-info"]')).toBe(ours);
  for (const control of ['.btn', '.input']) expect(await family(control), control).toBe(ours);
});
