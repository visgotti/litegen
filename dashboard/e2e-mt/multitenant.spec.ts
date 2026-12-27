import { test, expect } from '@playwright/test';
import { vendorsSay } from './support';

// Backend (litegen binary, hosted mode) is served directly on :5199 by the
// playwright.multitenant.config.ts webServer. The dashboard (vite on :5274)
// proxies /v1 etc. to it so session cookies are same-origin.
const BACKEND = 'http://127.0.0.1:5199';
const PW = 'super-secret-password-123';

// Unique suffix so reruns against a (theoretically) shared DB never collide.
// The DB is recreated each run via `rm -f` in the webServer command, but unique
// emails make local debugging reruns painless too.
const rand = () => Math.random().toString(36).slice(2, 10);

test('hosted multi-tenant: signup, apps, keys, BYO creds, invites, isolation, real API auth', async ({
  page,
  browser,
}) => {
  // Backend lowercases emails on signup/invite, so use lowercase to match the
  // rendered values exactly.
  const ownerAEmail = `ownera+${rand()}@litegen.test`;
  const memberAEmail = `membera+${rand()}@litegen.test`;
  const ownerBEmail = `ownerb+${rand()}@litegen.test`;

  // ─── 1. Sign up org A owner ──────────────────────────────────────────────────
  await page.goto('/signup');
  await page.locator('[data-testid="signup-org-name"]').fill('Acme A');
  await page.locator('[data-testid="signup-email"]').fill(ownerAEmail);
  await page.locator('[data-testid="signup-password"]').fill(PW);
  await page.locator('[data-testid="signup-confirm-password"]').fill(PW);
  await page.locator('[data-testid="signup-submit"]').click();
  await page.waitForURL('**/');

  // Full reload so TenantProvider re-runs /auth/me and populates orgs/apps
  // (SPA navigate('/') after signup does not remount the provider).
  await page.goto('/');
  await expect(page.locator('[data-testid="user-menu-email"]')).toContainText(ownerAEmail, {
    timeout: 15_000,
  });
  const orgSwitcher = page.locator('[data-testid="org-switcher"]');
  await expect(orgSwitcher).toBeVisible({ timeout: 15_000 });
  // The only one they are in: there is nothing to choose.
  await expect(orgSwitcher).toHaveText('Acme A');

  // ─── 2. Create a 2nd app ─────────────────────────────────────────────────────
  await page.goto('/organization');
  await page.locator('[data-testid="app-create-name"]').fill('staging');
  await page.locator('[data-testid="app-create-submit"]').click();
  // An app-row for "staging" appears (rows are keyed by app id; match by text).
  await expect(
    page.locator('[data-testid^="app-row-"]').filter({ hasText: 'staging' }),
  ).toBeVisible({ timeout: 15_000 });

  // ─── 3. Create an API key ────────────────────────────────────────────────────
  await page.goto('/keys');
  await expect(page.locator('table')).toBeVisible({ timeout: 15_000 });
  await page.locator('[data-testid="new-key-name"]').fill('prod-key');
  await page.locator('[data-testid="new-key-scopes"]').fill('generate,read');
  await page.locator('[data-testid="create-key-btn"]').click();

  const secretLocator = page.locator('[data-testid="key-secret"]');
  await expect(secretLocator).toBeVisible({ timeout: 15_000 });
  const secret = (await secretLocator.textContent())!.trim();
  expect(secret.startsWith('sk_live_')).toBe(true);

  const publicIdLocator = page.locator('[data-testid="key-public-id"]');
  const publicId = (await publicIdLocator.textContent())!.trim();
  expect(publicId.startsWith('pk_live_')).toBe(true);

  // ─── 4. Configure org-level provider key on /providers ──────────────────────
  await vendorsSay(page);
  const rawCredSecret = 'fal-made-up-abcd1234';
  await page.goto('/providers');
  await page.locator('[data-testid="provider-toggle-fal"]').click();
  await page.locator('[data-testid="provider-key-field-fal-key-0"]').fill(rawCredSecret);
  await page.locator('[data-testid="provider-key-save-fal"]').click();
  await expect(page.locator('[data-testid="provider-section-fal"]')).toContainText('configured', {
    timeout: 15_000,
  });
  // The raw secret must never be rendered back to the page.
  await expect(page.locator('body')).not.toContainText(rawCredSecret);

  // A new organization may use every model, until it chooses among them.
  await page.locator('[data-testid="provider-toggle-mock"]').click();
  await expect(page.getByTestId('pool-mode-all')).toBeChecked();
  await expect(page.locator('[data-testid="provider-model-enable-mock/image-gen"]')).toBeChecked();

  // Model detail drawer shows pricing info.
  await page.locator('[data-testid="provider-model-open-mock/image-gen"]').click();
  await expect(page.locator('[data-testid="model-detail-panel"]')).toBeVisible();
  await expect(page.locator('[data-testid="model-detail-panel"]')).toContainText('Pricing');

  // ─── 5. Invite a member ──────────────────────────────────────────────────────
  // No email goes out: the page hands over the invitation's link to copy, to
  // this dashboard's own accept page (the server's invite_url, built from its
  // public URL, is for API callers), and lists the invitation until it is used.
  await page.goto('/members');
  await page.locator('[data-testid="members-invite-btn"]').click();
  await page.locator('[data-testid="invite-email"]').fill(memberAEmail);
  await page.locator('[data-testid="invite-role"]').selectOption('member');
  const created = page.waitForResponse(r => r.request().method() === 'POST' && /^\/v1\/orgs\/[^/]+\/members$/.test(new URL(r.url()).pathname));
  await page.locator('[data-testid="invite-send"]').click();
  const invitation = (await (await created).json()) as { token: string };
  const inviteLink = page.getByTestId('invite-link');
  await expect(inviteLink).toBeVisible({ timeout: 15_000 });
  const link = await inviteLink.inputValue();
  expect(link).toBe(`http://127.0.0.1:5274/invite/${invitation.token}`);
  await expect(page.getByTestId('invite-modal')).not.toContainText('Invitation sent');
  await page.getByTestId('invite-close').click();
  await expect(inviteLink).toHaveCount(0);
  await expect(page.getByTestId(`invitation-row-${memberAEmail}`)).toContainText('member');

  // ─── 6. Accept invite as member in a fresh context ───────────────────────────
  const memberCtx = await browser.newContext();
  const mp = await memberCtx.newPage();
  try {
    await mp.goto(link);
    await expect(mp.locator('[data-testid="accept-email"]')).toContainText(memberAEmail, {
      timeout: 15_000,
    });
    await mp.locator('[data-testid="accept-password"]').fill(PW);
    await mp.locator('[data-testid="accept-confirm-password"]').fill(PW);
    await mp.locator('[data-testid="accept-submit"]').click();
    await mp.waitForURL('**/');
    await mp.goto('http://127.0.0.1:5274/');
    await expect(mp.locator('[data-testid="user-menu-email"]')).toContainText(memberAEmail, {
      timeout: 15_000,
    });

    // As the member, /members must NOT show the invite button (role-gated).
    await mp.goto('http://127.0.0.1:5274/members');
    await expect(mp.locator('[data-testid="members-table"]')).toBeVisible({ timeout: 15_000 });
    await expect(mp.locator('[data-testid="members-invite-btn"]')).toHaveCount(0);
  } finally {
    await memberCtx.close();
  }
  // Used, so no longer pending: the member is listed instead.
  await page.goto('/members');
  await expect(page.locator(`[data-testid="member-row-${memberAEmail}"]`)).toBeVisible({ timeout: 15_000 });
  await expect(page.getByTestId(`invitation-row-${memberAEmail}`)).toHaveCount(0);

  // ─── 7. Cross-tenant isolation: org B owner ──────────────────────────────────
  const ctxB = await browser.newContext();
  const pb = await ctxB.newPage();
  try {
    await pb.goto('http://127.0.0.1:5274/signup');
    await pb.locator('[data-testid="signup-org-name"]').fill('Acme B');
    await pb.locator('[data-testid="signup-email"]').fill(ownerBEmail);
    await pb.locator('[data-testid="signup-password"]').fill(PW);
    await pb.locator('[data-testid="signup-confirm-password"]').fill(PW);
    await pb.locator('[data-testid="signup-submit"]').click();
    await pb.waitForURL('**/');
    await pb.goto('http://127.0.0.1:5274/');
    await expect(pb.locator('[data-testid="user-menu-email"]')).toContainText(ownerBEmail, {
      timeout: 15_000,
    });

    const orgSwitcherB = pb.locator('[data-testid="org-switcher"]');
    await expect(orgSwitcherB).toBeVisible({ timeout: 15_000 });
    await expect(orgSwitcherB, 'and no other to choose').toHaveText('Acme B');

    // Org B has no keys.
    await pb.goto('http://127.0.0.1:5274/keys');
    await expect(pb.locator('table')).toBeVisible({ timeout: 15_000 });
    await expect(pb.locator('[data-testid^="key-row-"]')).toHaveCount(0);
  } finally {
    await ctxB.close();
  }

  // ─── 8. Use the captured key via the real API ────────────────────────────────
  // Call the backend directly on :5199 with the sk_live_ secret — proves the
  // minted key authenticates over real HTTP, scoped to org A's tenant.
  const r = await page.request.post(`${BACKEND}/v1/images/generations`, {
    headers: { Authorization: `Bearer ${secret}` },
    data: { model: 'mock/image-gen', prompt: 'a cat' },
  });
  expect(r.status()).toBe(200);

  // ─── 9. Mint a key under the "staging" app; assert second-app generation ─────
  // Switch the active app to "staging" via the header app-switcher, then mint a
  // key scoped to that app. The generation proves a non-first app in the org can
  // authenticate and generate; the mock provider is credential-free so this is
  // second-app auth coverage, not org-credential resolution proof.
  await page.goto('/');
  const appSwitcher = page.locator('[data-testid="app-switcher"]');
  await expect(appSwitcher).toBeVisible({ timeout: 15_000 });
  await appSwitcher.selectOption({ label: 'staging' });
  // Confirm selection reflects the staging app.
  await expect(appSwitcher.locator('option:checked')).toHaveText('staging');

  await page.goto('/keys');
  await expect(page.locator('table')).toBeVisible({ timeout: 15_000 });
  await page.locator('[data-testid="new-key-name"]').fill('staging-key');
  await page.locator('[data-testid="new-key-scopes"]').fill('generate,read');
  await page.locator('[data-testid="create-key-btn"]').click();

  const stagingSecretLocator = page.locator('[data-testid="key-secret"]');
  await expect(stagingSecretLocator).toBeVisible({ timeout: 15_000 });
  const stagingSecret = (await stagingSecretLocator.textContent())!.trim();
  expect(stagingSecret.startsWith('sk_live_')).toBe(true);

  // Second-app generation: staging app key authenticating against the org-level
  // mock provider config (credential-free). Proves non-first app can generate.
  const r2 = await page.request.post(`${BACKEND}/v1/images/generations`, {
    headers: { Authorization: `Bearer ${stagingSecret}` },
    data: { model: 'mock/image-gen', prompt: 'a dog' },
  });
  expect(r2.status()).toBe(200);
});

test('hosted multi-tenant: a pending invitation is listed, and a revoked one no longer opens', async ({ page, browser }) => {
  const owner = `inv+${rand()}@litegen.test`;
  const kept = `kept+${rand()}@litegen.test`;
  const revoked = `revoked+${rand()}@litegen.test`;
  await page.goto('/signup');
  await page.getByTestId('signup-org-name').fill('Invites Co');
  await page.getByTestId('signup-email').fill(owner);
  await page.getByTestId('signup-password').fill(PW);
  await page.getByTestId('signup-confirm-password').fill(PW);
  await page.getByTestId('signup-submit').click();
  await page.waitForURL('**/');
  await page.goto('/');
  await expect(page.getByTestId('user-menu-email')).toContainText(owner, { timeout: 15_000 });

  const invite = async (email: string, role: 'member' | 'viewer') => {
    await page.goto('/members');
    await page.getByTestId('members-invite-btn').click();
    await page.getByTestId('invite-email').fill(email);
    await page.getByTestId('invite-role').selectOption(role);
    await page.getByTestId('invite-send').click();
    const link = await page.getByTestId('invite-link').inputValue({ timeout: 15_000 });
    await page.getByTestId('invite-close').click();
    return link;
  };
  await invite(kept, 'viewer');
  const revokedLink = await invite(revoked, 'member');

  // Both are pending, as GET /v1/orgs/{id}/invitations serves them.
  await expect(page.getByTestId(`invitation-row-${kept}`)).toContainText('viewer');
  await expect(page.getByTestId(`invitation-row-${revoked}`)).toContainText('member');
  const listed = page.waitForResponse(r => r.request().method() === 'GET' && /^\/v1\/orgs\/[^/]+\/invitations$/.test(new URL(r.url()).pathname));
  const gone = page.waitForResponse(r => r.request().method() === 'DELETE' && /^\/v1\/orgs\/[^/]+\/invitations\/[^/]+$/.test(new URL(r.url()).pathname));
  await page.getByTestId(`invitation-revoke-${revoked}`).click();
  await page.getByTestId('confirm-ok').click();
  expect((await gone).status()).toBe(204);
  await listed;
  await expect(page.getByTestId(`invitation-row-${revoked}`)).toHaveCount(0);
  await expect(page.getByTestId(`invitation-row-${kept}`)).toBeVisible();

  // The revoked link opens nothing.
  const ctx = await browser.newContext();
  try {
    const stranger = await ctx.newPage();
    await stranger.goto(revokedLink);
    await expect(stranger.getByText('Invitation not found')).toBeVisible({ timeout: 15_000 });
  } finally {
    await ctx.close();
  }
});

test('hosted multi-tenant: BYO S3 storage configure, persist-without-secret, remove', async ({ page }) => {
  const rand = () => Math.random().toString(36).slice(2, 10);
  const owner = `stg+${rand()}@litegen.test`;
  const PW = 'super-secret-password-123';
  const SECRET = 'super-secret-access-key-DO-NOT-ECHO';

  // Sign up org + first app.
  await page.goto('/signup');
  await page.locator('[data-testid="signup-org-name"]').fill('Storage Co');
  await page.locator('[data-testid="signup-email"]').fill(owner);
  await page.locator('[data-testid="signup-password"]').fill(PW);
  await page.locator('[data-testid="signup-confirm-password"]').fill(PW);
  await page.locator('[data-testid="signup-submit"]').click();
  await page.waitForURL('**/');
  await page.goto('/');
  await expect(page.locator('[data-testid="user-menu-email"]')).toContainText(owner, { timeout: 15_000 });

  // Configure storage.
  await page.goto('/organization');
  await page.locator('[data-testid="storage-bucket"]').fill('e2e-bucket');
  await page.locator('[data-testid="storage-region"]').fill('us-east-1');
  // Never called in this test. A name that never resolves (RFC 6761's
  // .invalid): hosted mode refuses a loopback or private endpoint (SSRF), and
  // accepts a name that doesn't resolve yet, checking it again at every use.
  await page.locator('[data-testid="storage-endpoint"]').fill('https://s3.e2e-bucket.invalid');
  await page.locator('[data-testid="storage-access-key-id"]').fill('AKIAE2E1234');
  await page.locator('[data-testid="storage-secret"]').fill(SECRET);
  await page.locator('[data-testid="storage-save"]').click();
  await expect(page.locator('[data-testid="storage-configured"]')).toContainText('e2e-bucket', { timeout: 15_000 });

  // Reload → config persists; bucket shown; secret NEVER rendered; hint shown.
  await page.goto('/organization');
  await expect(page.locator('[data-testid="storage-configured"]')).toContainText('e2e-bucket', { timeout: 15_000 });
  await expect(page.locator('[data-testid="storage-configured"]')).toContainText('…1234');
  await expect(page.locator('[data-testid="storage-secret"]')).toHaveValue('');
  await expect(page.locator('body')).not.toContainText(SECRET);

  // Remove → configured banner disappears.
  await page.locator('[data-testid="storage-remove"]').click();
  await page.getByTestId('confirm-ok').click();
  await expect(page.locator('[data-testid="storage-configured"]')).toHaveCount(0, { timeout: 15_000 });
});
