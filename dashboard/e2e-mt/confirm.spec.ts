import { test, expect } from '@playwright/test';
import { asks, dialog, newMember, newOwner, openKey, rand, sent } from './support';

// What can't be undone asks first (playwright.multitenant.config.ts): one
// dialog, which names the target and what is lost. Nothing is sent before the
// answer, and handing over or deleting an organization takes its name.

test('removing a member and handing over the organization ask first, by name', async ({ page, browser }) => {
  const owner = await newOwner(page, 'Handover Co');
  const member = await newMember(browser, owner, 'member');
  const admin = await newMember(browser, owner, 'admin');
  try {
    await page.goto('/members');
    await asks(page, page.getByTestId(`member-remove-${member.email}`), [member.email, 'Handover Co'], 'DELETE', /\/members\/[^/]+$/);
    await expect(page.getByTestId(`member-row-${member.email}`)).toHaveCount(0);
    await asks(page, page.getByTestId(`member-transfer-${admin.email}`), [admin.email, 'Handover Co'], 'POST', /\/transfer-owner$/, 'Handover Co');
    await expect(page.getByTestId(`member-role-${admin.email}`)).toContainText(/owner/i);
  } finally {
    await member.close();
    await admin.close();
  }
});

test('a change that met somebody else’s at the same moment can be tried again in place', async ({ page, browser }) => {
  const owner = await newOwner(page, 'Race Co');
  const member = await newMember(browser, owner, 'member');
  let met = false;
  await page.route(u => /\/members\/[^/]+$/.test(u.pathname), route => {
    if (met || route.request().method() !== 'PATCH') return route.fallback();
    met = true;
    return route.fulfill({ status: 409, json: { error: { type: 'conflict', code: 'changed_meanwhile', message: "Somebody else keeps changing this person's role. Look at it again, then try again." } } });
  });
  try {
    await page.goto('/members');
    await page.getByTestId(`member-edit-${member.email}`).click();
    await page.getByTestId(`member-edit-role-${member.email}`).selectOption('viewer');
    const again = page.waitForRequest(r => r.method() === 'GET' && /\/members$/.test(new URL(r.url()).pathname));
    await page.getByTestId(`member-edit-save-${member.email}`).click();
    await expect(page.getByTestId('person-error')).toContainText('Look at it again');
    await again; // the list on screen may be the old one
    await page.getByTestId('person-error-retry').click();
    await expect(page.getByTestId(`member-role-${member.email}`)).toContainText(/viewer/i);
    await expect(page.getByTestId('person-error')).toHaveCount(0);
  } finally {
    await member.close();
  }
});

test('leaving is its own action, and asks', async ({ page, browser }) => {
  const owner = await newOwner(page, 'Leaving Co');
  // Any of them but the Owner, who hands the organization over first.
  await page.goto('/members');
  await expect(page.getByTestId(`member-row-${owner.email}`)).toBeVisible();
  await expect(page.getByTestId('member-leave')).toHaveCount(0);
  for (const role of ['admin', 'viewer'] as const) {
    const leaver = await newMember(browser, owner, role);
    try {
      await leaver.page.goto('/members');
      await expect(leaver.page.getByTestId(`member-remove-${leaver.email}`)).toHaveCount(0);
      await asks(leaver.page, leaver.page.getByTestId('member-leave'), ['Leaving Co'], 'DELETE', /\/members\/[^/]+$/);
      await expect(leaver.page.getByTestId('no-org')).toBeVisible();
    } finally {
      await leaver.close();
    }
  }
});

test('deleting an application, its bucket and the organization ask first', async ({ page }) => {
  const owner = await newOwner(page, 'Deleting Co');
  const { id } = await owner.call<{ id: string }>('POST', `/v1/orgs/${owner.org}/apps`, { name: 'Doomed app' });
  await page.goto('/organization');
  await asks(page, page.getByTestId(`app-delete-${id}`), ['Doomed app', 'keys'], 'DELETE', /^\/v1\/apps\/[^/]+$/);
  await expect(page.getByTestId(`app-row-${id}`)).toHaveCount(0);

  await owner.call('PUT', `/v1/apps/${owner.app}/storage`, {
    bucket_name: 'gone-bucket', region: 'us-east-1', endpoint_url: 'https://s3.gone-bucket.invalid', access_key_id: 'AKIAGONE0001', secret_access_key: 'secret-gone',
  });
  await page.reload();
  await asks(page, page.getByTestId('storage-remove'), ['gone-bucket'], 'DELETE', /\/storage$/);
  await expect(page.getByTestId('storage-configured')).toHaveCount(0);

  await asks(page, page.getByTestId('access-revoke'), ['link'], 'POST', /\/access\/revoke-links$/);

  await asks(page, page.getByTestId('org-delete'), ['Deleting Co'], 'DELETE', /^\/v1\/orgs\/[^/]+$/, 'Deleting Co');
  await expect(page.getByTestId('no-org')).toBeVisible();
});

test('rotating and revoking a key ask first', async ({ page }) => {
  const owner = await newOwner(page, 'Rotating Co');
  const { id } = await owner.call<{ id: string }>('POST', '/v1/keys', { name: 'production', scopes: 'generate' });
  await page.goto('/keys');
  await openKey(page, id);
  await asks(page, page.getByTestId(`key-rotate-${id}`), ['production'], 'POST', /\/rotate$/);
  await expect(page.getByTestId('key-rotate-result-banner')).toBeVisible();
  await expect(page.getByTestId('key-panel'), 'nothing stands before the secret').toHaveCount(0);
  await openKey(page, id);
  await asks(page, page.getByTestId(`revoke-key-${id}`), ['production'], 'DELETE', /^\/v1\/keys\/[^/]+$/);
  await expect(page.getByTestId('key-panel-status')).toHaveText('revoked');
});

test('removing limits, spend, an end user, a vendor key and an invitation ask first', async ({ page }) => {
  const owner = await newOwner(page, 'Tidy Co');
  const invitee = `invitee+${rand()}@litegen.test`;
  await owner.call('PUT', `/v1/orgs/${owner.org}/limits`, { max_budget_usd: 5 });
  await owner.call('POST', '/v1/end-users', { id: 'cust_1' });
  await owner.call('POST', `/v1/orgs/${owner.org}/provider-credentials`, { provider: 'fal', credentials: { api_keys: [{ key: 'fal-key-9999' }] } });
  await owner.call('POST', `/v1/orgs/${owner.org}/members`, { email: invitee, role: 'viewer' });

  await page.goto('/budgets');
  await asks(page, page.getByTestId('org-limits-reset'), ['the budget of the organization'], 'POST', /\/limits\/reset$/);
  await asks(page, page.getByTestId('org-limits-remove'), ['the budget of the organization'], 'DELETE', /\/limits$/);
  await page.goto('/end-users');
  await asks(page, page.getByTestId('end-user-delete-cust_1'), ['cust_1'], 'DELETE', /^\/v1\/end-users\/cust_1$/);
  await page.goto('/providers');
  await asks(page, page.getByTestId('provider-key-delete-fal'), ['fal'], 'DELETE', /\/provider-credentials\/fal$/);
  await page.goto('/members');
  await asks(page, page.getByTestId(`invitation-revoke-${invitee}`), [invitee], 'DELETE', /\/invitations\/[^/]+$/);
});

test("deleting a generation's files asks in the same dialog, from the trace and the list", async ({ page }) => {
  const owner = await newOwner(page, 'Files Co');
  const made = await owner.call<{ id: string }>('POST', '/v1/images/generations', { model: 'mock/image-gen', prompt: 'a vase' });
  let native = 0;
  page.on('dialog', d => { native += 1; void d.dismiss(); });
  await page.goto('/generations');
  await page.getByTestId(`gen-expand-${made.id}`).click();
  await asks(page, page.getByTestId(`gen-revoke-links-${made.id}`), ['link'], 'POST', /\/revoke-links$/);
  await page.getByRole('link', { name: 'Logs' }).click();
  await page.getByTestId(`logs-row-${made.id}`).click();
  await asks(page, page.getByTestId('trace-delete-files'), ['prompt'], 'DELETE', /^\/v1\/generations\/[^/]+$/);
  expect(native, 'no browser prompt').toBe(0);
});

test('the dialog takes the keyboard: focus moves in, Escape cancels, focus returns', async ({ page }) => {
  const owner = await newOwner(page, 'Keyboard Co');
  const { id } = await owner.call<{ id: string }>('POST', '/v1/keys', { name: 'typed', scopes: 'generate' });
  const calls = sent(page, ['DELETE'], /^\/v1\/keys\//);
  await page.goto('/keys');
  await openKey(page, id);
  const revoke = page.getByTestId(`revoke-key-${id}`);
  await revoke.focus();
  await page.keyboard.press('Enter');
  await expect(page.getByRole('alertdialog')).toBeVisible();
  await expect(page.getByTestId('confirm-cancel'), 'the safe answer has the focus').toBeFocused();
  await page.keyboard.press('Escape');
  await expect(dialog(page)).toHaveCount(0);
  await expect(revoke).toBeFocused();
  expect(calls).toEqual([]);
});
