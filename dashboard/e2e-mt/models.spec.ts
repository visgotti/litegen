import { test, expect, type Page } from '@playwright/test';
import { dayText, listing, newMember, newOwner, type Listed } from './support';

// The Models page: which models it shows first, what they cost, and the way
// from one to trying it, on a hosted gateway whose test models are on and
// where no provider has a key.

const rows = (page: Page) => page.locator('[data-testid^="model-row-"]');
const ids = async (page: Page) => rows(page).evaluateAll(all => all.map(r => r.getAttribute('data-testid')!.slice('model-row-'.length)));

test('the models that can be used here come first, and all of them are a press away', async ({ page }) => {
  await newOwner(page, 'First Co');
  await page.goto('/models');
  await expect(rows(page).first()).toBeVisible();
  expect((await ids(page)).every(id => id.startsWith('mock/'))).toBe(true);
  const usable = await rows(page).count();
  await expect(page.getByTestId('models-show-usable')).toHaveText(`Can be used here ${usable}`);

  // One that isn't among them is a press away as well.
  await page.getByTestId('models-filter-text').fill('trellis');
  await expect(rows(page)).toHaveCount(0);
  await page.getByTestId('models-look-in-all').click();
  await expect(page.getByTestId('model-row-fal/trellis')).toBeVisible();
  await page.getByTestId('models-filter-text').fill('');
  await expect(page.getByTestId('models-show-all')).toHaveAttribute('aria-selected', 'true');
  await expect.poll(() => rows(page).count()).toBeGreaterThan(usable + 100);
  const lacking = page.getByTestId('model-row-fal/trellis');
  await expect(lacking.getByText('no key')).toBeVisible();
  await expect(lacking.locator('.unhealthy'), 'nobody set it up: that is no failure').toHaveCount(0);
  await expect(page.getByTestId('model-row-mock/image-gen')).toContainText('available');

  // Where nothing can be used, there is nothing to put first, and what to do is said.
  await listing(page, () => false);
  await page.goto('/models');
  await expect(page.getByTestId('models-none')).toContainText('No model can be used here yet');
  await expect(page.getByTestId('models-none').getByRole('link')).toHaveAttribute('href', '/providers');
  await expect(page.getByTestId('models-show-all')).toHaveCount(0);
  await expect(page.getByTestId('model-row-fal/trellis')).toBeVisible();
  await expect(page.locator('[data-testid^="model-row-mock/"]'), 'a test model is shown only where it runs').toHaveCount(0);
});

test('what a model can do narrows the list, folded away until it is wanted', async ({ page }) => {
  await newOwner(page, 'Able Co');
  await page.goto('/models');
  const rigs = page.getByTestId('models-filter-capability-supports_rig');
  await expect(rows(page).first()).toBeVisible();
  await expect(rigs).toBeHidden();
  await page.getByText('Abilities').click();
  await expect(page.getByTestId('models-abilities')).toContainText('Auto-rigging');
  await rigs.check();
  await expect.poll(() => ids(page)).toEqual(['mock/all-params-3d']);

  // What the list is narrowed by is in the address: a reload keeps it, and says so while it is folded.
  await page.getByTestId('models-filter-text').fill('3d params');
  await expect(page).toHaveURL(/q=3d/);
  await page.reload();
  await expect(rigs).toBeHidden();
  await expect(page.locator('[data-testid="models-abilities"] summary')).toHaveText('Abilities: Auto-rigging');
  await expect(page.getByTestId('models-filter-text')).toHaveValue('3d params');
  expect(await ids(page)).toEqual(['mock/all-params-3d']);
});

test('a clip’s price is by the second, with what the default length comes to, and the list sorts by it', async ({ page }) => {
  const owner = await newOwner(page, 'Price Co');
  const { data } = await owner.call<{ data: Array<Listed & { pricing: { base_cost_usd: number; usd_per_second?: number | null; default_seconds?: number | null } }> }>('GET', '/v1/models?provider=mock&media_type=video');
  const pricing = (id: string) => data.find(m => m.id === id)!.pricing;
  expect(pricing('mock/priced-video')).toMatchObject({ base_cost_usd: 0.5, usd_per_second: 0.1, default_seconds: 5 });
  expect(pricing('mock/priced-edit-video').usd_per_second, 'as long as its source is').toBe(0.06);
  await page.goto('/models?type=video');
  await expect(page.getByTestId('model-row-mock/priced-video')).toContainText('$0.10 / s');
  await expect(page.getByTestId('model-row-mock/priced-video')).toContainText('$0.50 for 5 s');
  await expect(page.getByTestId('model-row-mock/priced-edit-video')).toContainText('$0.06 / s');
  await expect(page.getByTestId('model-row-mock/expensive-video'), 'the same whatever the length').toContainText('$0.50 / clip');
  await page.getByRole('button', { name: 'Price', exact: true }).click();
  const priced = ['mock/priced-edit-video', 'mock/priced-video', 'mock/expensive-video'];
  const order = async () => (await ids(page)).filter(id => priced.includes(id));
  await expect.poll(order, 'the cheapest first').toEqual(priced);
  await page.getByRole('button', { name: 'Price', exact: true }).click();
  await expect.poll(order).toEqual(priced.toReversed());

  await page.getByTestId('model-open-mock/priced-video').click();
  await expect(page.getByTestId('model-detail-price')).toContainText('$0.10 / s · $0.50 for 5 s');
  // The same wherever a model is chosen.
  await page.getByTestId('model-detail-try').click();
  await page.getByTestId('playground-model').click();
  await expect(page.getByTestId('playground-model-option-mock/priced-video')).toContainText('$0.10 / s');
});

test('a model’s panel leads to trying it, and Back to the panel; one without a key says what is missing', async ({ page, browser }) => {
  const owner = await newOwner(page, 'Try Co');
  await page.goto('/models');
  await page.getByTestId('model-open-mock/mesh-3d').click();
  await expect(page.getByTestId('model-detail-needs')).toHaveCount(0);
  await page.getByTestId('model-detail-try').click();
  await expect(page.getByTestId('playground-model')).toHaveValue('mock/mesh-3d');
  await page.goBack();
  await expect(page.getByTestId('model-detail-panel')).toContainText('mock/mesh-3d');
  await page.getByTestId('model-detail-close').click();
  await expect(page.getByTestId('model-detail-panel')).toHaveCount(0);
  await expect(page).toHaveURL(/\/models$/);

  const lacking = '/models?model=openai%2Fgpt-image-2.6-flare';
  await page.goto(lacking);
  await expect(page.getByTestId('model-detail-needs')).toContainText('no openai key');
  await expect(page.getByTestId('model-detail-try')).toHaveCount(0);
  await page.getByTestId('model-detail-needs').getByRole('link', { name: 'Add a key' }).click();
  await expect(page).toHaveURL(/\/providers\?open=openai$/);

  // Whoever can't store one is told whom to ask; who can't make anything isn't sent to try.
  const member = await newMember(browser, owner, 'member');
  await member.page.goto(lacking);
  await expect(member.page.getByTestId('model-detail-needs')).toContainText('An owner or admin');
  await expect(member.page.getByTestId('model-detail-needs').getByRole('link')).toHaveCount(0);
  await member.close();
  const viewer = await newMember(browser, owner, 'viewer');
  await viewer.page.goto('/models?model=mock%2Fmesh-3d');
  await expect(viewer.page.getByTestId('model-detail-panel')).toContainText('Pricing');
  await expect(viewer.page.getByTestId('model-detail-try')).toHaveCount(0);
  await viewer.close();
});

test('a model on its way out says when, before anybody chooses it', async ({ page }) => {
  const owner = await newOwner(page, 'Ending Co');
  const { data } = await owner.call<{ data: Array<Listed & { status: string; retires_at?: string; replaced_by?: string }> }>('GET', '/v1/models');
  const ending = data.find(m => m.status === 'deprecated' && m.retires_at && m.replaced_by)!;
  await page.goto('/models?all=1');
  await expect(page.getByTestId(`model-row-${ending.id}`)).toContainText(`ends ${dayText(new Date(`${ending.retires_at}T12:00`))}`);
  // And where it is tried, with the way to the one that follows it.
  await page.goto(`/playground?model=${encodeURIComponent(ending.id)}`);
  await expect(page.getByTestId('playground-model-ends')).toContainText(dayText(new Date(`${ending.retires_at}T12:00`)));
  await page.getByTestId('playground-model-ends').getByRole('button', { name: ending.replaced_by }).click();
  await expect(page.getByTestId('playground-model')).toHaveValue(ending.replaced_by!);
});
