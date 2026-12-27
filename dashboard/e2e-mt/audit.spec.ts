import { test, expect, type Page } from '@playwright/test';
import { newMember, newOwner } from './support';

// The audit log (playwright.multitenant.config.ts), read when something is
// gone: it names what went, says what changed, and shows all that one person
// did, or all that was done to one key.

const rows = (page: Page) => page.locator('[data-testid^="audit-row-"]');
const entry = (page: Page, action: string) => rows(page).filter({ hasText: action });

test('what was removed, revoked and deleted is named, and what was changed is said', async ({ page, browser }) => {
  const owner = await newOwner(page, 'Gone Again Co');
  const member = await newMember(browser, owner, 'member');
  await member.close();
  const key = await owner.call<{ id: string }>('POST', '/v1/keys', { name: 'iOS app', scopes: 'generate' });
  const { id: app } = await owner.call<{ id: string }>('POST', `/v1/orgs/${owner.org}/apps`, { name: 'Old mobile app' });
  for (const max_budget_usd of [5, 10]) await owner.call('PUT', `/v1/keys/${key.id}/limits`, { max_budget_usd });
  await owner.call('DELETE', `/v1/orgs/${owner.org}/members/${member.id}`);
  await owner.call('DELETE', `/v1/apps/${app}`);
  await owner.call('DELETE', `/v1/keys/${key.id}`);

  await page.goto('/audit');
  await expect(entry(page, 'org.member.remove')).toContainText(member.email);
  await expect(entry(page, 'org.app.delete')).toContainText('Old mobile app');
  await expect(entry(page, 'key.revoke')).toContainText('iOS app');
  const changed = entry(page, 'limits.update').filter({ hasText: 'max_budget_usd: 5 → 10' });
  await expect(changed).toHaveCount(1);
  await expect(changed, 'by the name of whom it holds').toContainText('iOS app');

  // The way to it, and to all that was done to it.
  await entry(page, 'key.revoke').click();
  const detail = page.locator('[data-testid^="audit-detail-"]');
  await expect(detail.getByRole('link', { name: 'iOS app' })).toHaveAttribute('href', `/keys?key=${key.id}`);
  await detail.getByTestId('audit-same-target').click();
  await expect(page).toHaveURL(new RegExp(`target_id=${key.id}`));
  await expect(rows(page)).toHaveCount(4);
  await expect(page.getByTestId('audit-filter-target_id').locator('option:checked')).toHaveText('iOS app (revoked)');
});

test('everything one person did, or one key, is chosen by name', async ({ page, browser }) => {
  const owner = await newOwner(page, 'Who Did Co');
  const admin = await newMember(browser, owner, 'admin');
  const manager = await owner.call<{ id: string; key: string }>('POST', '/v1/keys', { name: 'Manager', scopes: 'read,admin' });
  await admin.call('POST', '/v1/keys', { name: 'by the admin', scopes: 'generate' });
  const byKey = await page.request.post('/v1/keys', { headers: { authorization: `Bearer ${manager.key}` }, data: { name: 'by a key', scopes: 'read' } });
  expect(byKey.ok(), await byKey.text()).toBe(true);
  await admin.close();
  await page.goto('/audit');
  await expect(entry(page, 'key.create')).toHaveCount(3);
  await expect(entry(page, 'by a key'), 'a key by its name').toContainText('Manager');
  const only = async (who: string, made: string[]) => {
    await page.getByTestId('audit-filter-actor').selectOption({ label: who });
    await page.getByTestId('audit-filter-apply').click();
    await expect(entry(page, 'key.create')).toHaveCount(made.length);
    for (const name of made) await expect(entry(page, 'key.create').filter({ hasText: name })).toHaveCount(1);
  };
  await only(admin.email, ['by the admin']);
  await only('Manager', ['by a key']);
  await only(owner.email, ['scopes: read,admin', 'by a key']);
  await page.getByTestId('audit-filter-clear').click();
  await entry(page, 'by the admin').click();
  await page.getByTestId('audit-same-actor').click();
  await expect(page).toHaveURL(new RegExp(`actor=${admin.id}`));
  await expect(entry(page, 'key.create')).toHaveCount(1);
});
