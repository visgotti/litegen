import { test, expect } from '@playwright/test';

// A gateway as it is first started, and as most run for good: its test
// provider is off (it is for the other specs here, so it is put back), and no
// other has a key.

const BACKEND = 'http://127.0.0.1:5399';
const headers = { authorization: 'Bearer access-e2e-master' };

test('with the test models off nothing is offered that can’t run, and with them on the first picture is a press away', async ({ page, request }) => {
  const turn = async (enabled: boolean) => expect((await request.patch(`${BACKEND}/v1/admin/providers/mock`, { headers, data: { enabled } })).ok()).toBe(true);
  await turn(false);
  try {
    const signup = await page.request.post('/v1/auth/signup', { data: { email: `first-${Date.now().toString(36)}@example.com`, password: 'Password123!', org_name: 'First Co' } });
    expect(signup.ok(), await signup.text()).toBe(true);
    await page.goto('/playground');
    await expect(page.getByTestId('playground-none')).toContainText('No model can be used yet');
    await expect(page.getByTestId('playground-model')).toHaveValue('');
    await page.getByTestId('playground-model').click();
    await page.getByTestId('playground-model').fill('mock');
    await expect(page.getByTestId('playground-model-options')).toContainText('No model matches');
    await page.goto('/models');
    await expect(page.getByTestId('models-none')).toBeVisible();
    await expect(page.locator('[data-testid^="model-row-mock/"]')).toHaveCount(0);
  } finally {
    await turn(true);
  }
  await page.goto('/playground');
  await expect(page.getByTestId('playground-model')).toHaveValue('mock/visual-image-gen');
  await page.getByTestId('playground-prompt').fill('a first picture');
  await page.getByTestId('playground-generate').click();
  await expect(page.getByTestId('playground-image')).toBeVisible();
});
