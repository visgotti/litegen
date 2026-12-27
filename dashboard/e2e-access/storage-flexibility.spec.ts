import fs from 'fs';
import { test, expect, type APIRequestContext, type Page } from '@playwright/test';
import { chooseModel, feature, generateAndCapture } from '../e2e/support';

// Keeping nothing, revoking links, deleting files and the IAM-role storage
// form (docs/storage-access.md), driven from the dashboard against a real
// hosted backend (playwright.access.config.ts).

const BACKEND = 'http://127.0.0.1:5399';
const MASTER_KEY = 'access-e2e-master';
const PW = 'Password123!';
const RUN = Date.now().toString(36);

type Asset = { kind: string; format: string; url: string; expires_at?: string };

async function finished3d(request: APIRequestContext, key: string): Promise<{ id: string; assets: Asset[] }> {
  const headers = { authorization: `Bearer ${key}` };
  const submitted = await request.post(`${BACKEND}/v1/models3d/generations`, { headers, data: { model: 'mock/mesh-3d', prompt: 'a chair' } });
  expect(submitted.status(), await submitted.text()).toBe(200);
  const { id } = await submitted.json();
  for (let i = 0; i < 40; i++) {
    const v = await (await request.get(`${BACKEND}/v1/models3d/${id}`, { headers })).json();
    if (v.status === 'completed') return v;
    expect(v.status).not.toBe('failed');
    await new Promise(r => setTimeout(r, 250));
  }
  throw new Error(`3D job ${id} never finished`);
}

async function signUpOwner(page: Page) {
  await page.goto('/signup');
  await page.getByTestId('signup-org-name').fill('Keeps Co');
  await page.getByTestId('signup-email').fill(`keeper-${RUN}@keeps.example`);
  await page.getByTestId('signup-password').fill(PW);
  await page.getByTestId('signup-confirm-password').fill(PW);
  await page.getByTestId('signup-submit').click();
  await expect(page.getByTestId('org-switcher')).toBeVisible({ timeout: 15_000 });
}

async function saveAccess(page: Page) {
  const saved = page.waitForResponse(r => r.request().method() === 'PUT' && /^\/v1\/apps\/[^/]+\/access$/.test(new URL(r.url()).pathname));
  await page.getByTestId('access-save').click();
  expect((await saved).status()).toBe(200);
}

/** What a press on `testid` saves: the file's name, and its bytes in base64. */
async function savedBy(page: Page, testid: string): Promise<[name: string, bytes: string]> {
  const saving = page.waitForEvent('download');
  await page.getByTestId(testid).click();
  const saved = await saving;
  return [saved.suggestedFilename(), fs.readFileSync((await saved.path())!).toString('base64')];
}

test('keep nothing, revoke links, delete files, and an IAM role for the bucket', async ({ page, request, browser }) => {
  await feature('Sign up an owner, mint an API key');
  await signUpOwner(page);
  await page.goto('/keys');
  await page.getByTestId('new-key-name').fill('keeps-key');
  await page.getByTestId('new-key-scopes').fill('generate,read');
  await page.getByTestId('create-key-btn').click();
  const secret = (await page.getByTestId('key-secret').textContent())!.trim();

  await feature('The app keeps nothing: the Playground image comes back inline, and the log keeps no copy');
  await page.goto('/organization');
  await page.getByTestId('access-keep').selectOption('false');
  await saveAccess(page);
  await expect(page.getByTestId('access-effective')).toContainText('keeps nothing');
  await page.goto('/playground');
  await chooseModel(page, 'mock/visual-image-gen');
  await page.getByTestId('playground-prompt').fill('a lighthouse at dusk');
  const run = await generateAndCapture(page, /^\/v1\/images\/generations$/);
  const answer = run.answer as { id: string; data: Array<{ url?: string | null; b64_json?: string }> };
  expect(answer.data[0].b64_json, 'the image itself').toBeTruthy();
  expect(answer.data[0].url ?? null, 'no link to a copy').toBeNull();
  await expect(page.getByTestId('playground-image')).toBeVisible();
  // There is no file to open or to link to, only the picture itself to save.
  await expect(page.getByTestId('playground-image-open')).toHaveCount(0);
  expect(await savedBy(page, 'playground-image-download')).toEqual([expect.stringMatching(/^visual-image-gen-[0-9a-f]{8}\.png$/), answer.data[0].b64_json]);
  await page.goto('/logs');
  await page.getByTestId(`logs-row-${answer.id}`).click();
  await page.getByTestId('trace-tab-visual').click();
  await expect(page.getByTestId('trace-visual-not-kept')).toBeVisible();
  await page.getByTestId('trace-panel-close').click();

  await feature('Signed links by litegen: they work without credentials until revoked');
  await page.goto('/organization');
  await page.getByTestId('access-keep').selectOption('true');
  await page.getByTestId('access-mode').selectOption('signed');
  await page.getByTestId('access-signed-links').selectOption('litegen');
  await saveAccess(page);
  await expect(page.getByTestId('access-effective')).toContainText('signed links by litegen');
  const mesh = await finished3d(request, secret);
  const link = mesh.assets[0].url;
  expect(link).toContain('/assets/0/signed?');
  expect((await request.get(link)).status(), 'no credentials needed').toBe(200);
  await page.getByTestId('access-revoke').click();
  await page.getByTestId('confirm-ok').click();
  await expect(page.getByTestId('access-revoked-at')).toBeVisible();
  const revoked = await request.get(link);
  expect(revoked.status()).toBe(403);
  expect((await revoked.json()).error.code).toBe('link_revoked');

  await feature('Signed and private: a GIF video previews as an image, though neither link says that it is one');
  for (const mode of ['signed', 'private']) {
    await page.goto('/organization');
    await page.getByTestId('access-mode').selectOption(mode);
    await saveAccess(page);
    await page.goto('/playground');
    await chooseModel(page, 'mock/visual-video-gen');
    await page.getByTestId('playground-prompt').fill('a bouncing ball');
    const { done } = await generateAndCapture(page, /^\/v1\/videos\/generations$/, /^\/v1\/videos\/[^/]+$/);
    expect(String(done!.video_url).includes('/signed?'), `the link is ${mode}`).toBe(mode === 'signed');
    const clip = page.getByTestId('playground-video');
    await expect(clip).toBeVisible({ timeout: 30_000 });
    await expect.poll(() => clip.evaluate((el: HTMLImageElement) => el.tagName === 'IMG' && el.naturalWidth > 0)).toBe(true);
    // A signed link opens for whoever has it; a private file's address for nobody, so it can only be saved. Neither says what the file is: its type does.
    await expect(page.getByTestId('playground-video-open')).toHaveCount(mode === 'signed' ? 1 : 0);
    await expect(page.getByTestId('playground-video-copy')).toHaveCount(mode === 'signed' ? 1 : 0);
    if (mode === 'signed') {
      await page.getByTestId('playground-video-copy').click();
      await expect(page.getByTestId('toast-info').last(), 'such a link stops working, which whoever gets it should know').toContainText('works until');
    }
    const [name, bytes] = await savedBy(page, 'playground-video-download');
    expect(name).toMatch(/^visual-video-gen-[0-9a-f]{8}\.gif$/);
    expect(Buffer.from(bytes, 'base64').subarray(0, 4).toString('latin1'), 'the clip itself').toBe('GIF8');
  }

  await feature('Delete a generation\'s files from its trace');
  await page.goto('/logs');
  await page.getByTestId(`logs-row-${mesh.id}`).click();
  await page.getByTestId('trace-delete-files').click();
  await page.getByTestId('confirm-ok').click();
  await expect.poll(async () => {
    const g = await (await request.get(`${BACKEND}/v1/generations/${mesh.id}`, { headers: { authorization: `Bearer ${secret}` } })).json();
    return g.files_deleted_reason ?? null;
  }).toBe('deleted');
  await page.getByTestId('trace-panel-close').click();

  await feature('An IAM role for the app\'s bucket: litegen shows the external ID to trust');
  await page.goto('/organization');
  await page.getByTestId('storage-credential-mode').selectOption('assume_role');
  await expect(page.getByTestId('storage-role-arn')).toBeVisible();
  await expect(page.getByTestId('storage-access-key-id')).toHaveCount(0);
  await expect(page.getByTestId('storage-external-id')).toHaveText(/^litegen-[0-9a-f]{32}$/);
  await expect(page.getByTestId('storage-fallback')).toBeChecked();

  await feature('The gateway admin revokes every litegen link');
  const admin = await browser.newContext({ baseURL: 'http://127.0.0.1:5374/' });
  const adminPage = await admin.newPage();
  await adminPage.addInitScript(key => localStorage.setItem('litegen_api_key', key), MASTER_KEY);
  await adminPage.goto('/gateway');
  await adminPage.getByTestId('gateway-tab-settings').click();
  await expect(adminPage.getByTestId('gateway-access-keep')).toBeVisible();
  await expect(adminPage.getByTestId('gateway-access-retention')).toBeVisible();
  await adminPage.getByTestId('gateway-revoke-links').click();
  await adminPage.getByTestId('confirm-ok').click();
  await expect(adminPage.getByTestId('gateway-revoked-at')).toBeVisible();
  await admin.close();
});
