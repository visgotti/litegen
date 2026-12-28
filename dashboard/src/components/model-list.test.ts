import { describe, expect, it } from 'vitest';
import type { ModelInfo } from '@litegen/sdk';
import { EXAMPLE_MODEL, availabilityOf, choices, firstChoice, fits, inOrder, offered, opensOn, priceOf, providersPrice, rateOf } from './model-list';

const model = (id: string, more: Record<string, unknown> = {}): ModelInfo => ({
  id, name: id.split('/')[1], provider: id.split('/')[0], media_type: 'image', status: 'active', is_available: true, tags: [],
  capabilities: { task: 'generate', supports_text_to_image: true }, pricing: { base_cost_usd: 0.04 }, ...more,
}) as unknown as ModelInfo;
const ids = (models: readonly ModelInfo[]) => models.map(m => m.id);

describe('whether a model can be used here', () => {
  it('is what the server says of it, a test model included', () => {
    expect(availabilityOf(model('openai/gpt-image-2'))).toBe('live');
    expect(availabilityOf(model('mock/image-gen'))).toBe('mock');
    expect(availabilityOf(model('openai/gpt-image-2', { is_available: false }))).toBe('setup');
    // Where the test provider is off its models run no more than others without a key.
    expect(availabilityOf(model('mock/image-gen', { is_available: false }))).toBe('setup');
  });

  it('leaves a test model out of every list where it can’t run', () => {
    const off = model('mock/image-gen', { is_available: false });
    expect(ids(offered([off, model('fal/flux', { is_available: false }), model('openai/gpt-image-2')]))).toEqual(['fal/flux', 'openai/gpt-image-2']);
    expect(ids(offered([model('mock/image-gen')]))).toEqual(['mock/image-gen']);
  });

  it('decides the order: those that work, the test models, then those that lack a key', () => {
    const list = [model('fal/z', { is_available: false }), model('mock/image-gen'), model('openai/b'), model('bfl/a')];
    expect(ids(inOrder(list))).toEqual(['bfl/a', 'openai/b', 'mock/image-gen', 'fal/z']);
  });
});

describe('the model one tries first', () => {
  const visible = model('mock/visual-image-gen', { pricing: { base_cost_usd: 0 } });
  const [dear, cheap] = [model('bfl/flux-pro', { pricing: { base_cost_usd: 0.06 } }), model('fal/flux-schnell', { pricing: { base_cost_usd: 0.003 } })];
  const clip = model('openai/a-clip', { media_type: 'video', pricing: { base_cost_usd: 0.001 } });
  const tool = model('openai/cutout', { capabilities: { task: 'generate', supports_text_to_image: false }, pricing: { base_cost_usd: 0.002 } });

  it('is a provider’s before a test model, the one the documents use first, then the cheapest', () => {
    expect(firstChoice([visible, dear, cheap, model(EXAMPLE_MODEL)])).toBe(EXAMPLE_MODEL);
    expect(firstChoice([visible, dear, cheap])).toBe('fal/flux-schnell');
    expect(firstChoice([model('openai/unpriced', { pricing: null }), dear]), 'one without a price comes last').toBe('bfl/flux-pro');
  });

  it('is a test model where no provider is set up, the one that draws something to see before the others', () => {
    expect(firstChoice([model('mock/image-gen', { pricing: { base_cost_usd: 0 } }), visible, model(EXAMPLE_MODEL, { is_available: false })])).toBe('mock/visual-image-gen');
    expect(firstChoice([model('mock/image-gen')])).toBe('mock/image-gen');
  });

  it('is none that can’t run, is on its way out, or draws no picture from words', () => {
    const no = [model(EXAMPLE_MODEL, { is_available: false }), model('openai/old', { status: 'deprecated' }), model('fal/segment', { capabilities: { task: 'segment', supports_text_to_image: true } }), clip, tool];
    expect(firstChoice(no)).toBeUndefined();
    expect(firstChoice([])).toBeUndefined();
  });

  it('is the one the Playground opens on, which else takes any that runs', () => {
    expect(opensOn([clip, tool, visible, dear])).toBe('bfl/flux-pro');
    expect(opensOn([tool, clip])).toBe('openai/a-clip');
    expect(opensOn([model('mock/visual-image-gen', { is_available: false }), model('fal/flux', { is_available: false })]), 'none is usable: none is chosen').toBe('');
  });
});

describe('finding a model', () => {
  const kling = model('fal/kling-video-v4.5-preview', { name: 'Kling Video v4.5 Preview', media_type: 'video', tags: ['text-to-video', 'image-to-video'] });
  const mesh = model('meshy/meshy-6', { name: 'Meshy 6', media_type: 'model3d', tags: ['3d', 'mesh'] });
  const flux = model('fal/flux-2-pro', { name: 'FLUX.2 [pro]', tags: ['text-to-image'] });
  const found = (typed: string) => ids([kling, mesh, flux].filter(m => fits(m, typed)));

  it('takes the words of its id and its name, in any order and any case', () => {
    expect(found('kling')).toEqual([kling.id]);
    expect(found('4.5 KLING')).toEqual([kling.id]);
    expect(found('flux.2')).toEqual([flux.id]);
    expect(found('fal')).toEqual([kling.id, flux.id]);
    expect(found('  ')).toEqual([kling.id, mesh.id, flux.id]);
    expect(found('veo')).toEqual([]);
  });

  it('takes the kind of thing it makes', () => {
    expect(found('video')).toEqual([kling.id]);
    expect(found('3d')).toEqual([mesh.id]);
    expect(found('image'), 'one that turns an image into a clip makes no image').toEqual([flux.id]);
    expect(found('image to video')).toEqual([kling.id]);
  });
});

describe('the models to pick from', () => {
  const list = [model('fal/flux', { is_available: false }), model('mock/image-gen'), model('openai/gpt-image-2')];

  it('are the usable ones first, and apart from them those that lack a key', () => {
    const { usable, others } = choices(list, '');
    expect([ids(usable), ids(others)]).toEqual([['openai/gpt-image-2', 'mock/image-gen'], ['fal/flux']]);
  });

  it('are searched all of them', () => {
    const { usable, others } = choices(list, 'flux');
    expect([ids(usable), ids(others)]).toEqual([[], ['fal/flux']]);
  });
});

describe('a model’s price', () => {
  const clip = (pricing: Record<string, number | null>) => priceOf(model('kling/v4-5', { media_type: 'video', pricing }));

  it('is by the second where it follows the length, with what the default clip comes to', () => {
    // The same rate was listed as $7.38, $2.46 and $1.23 for 30, 10 and 5 seconds.
    expect(clip({ base_cost_usd: 7.38, usd_per_second: 0.246, default_seconds: 30 })).toEqual({ rate: '$0.246 / s', note: '$7.38 for 30 s' });
    expect(clip({ base_cost_usd: 1.23, usd_per_second: 0.246, default_seconds: 5 })).toEqual({ rate: '$0.246 / s', note: '$1.23 for 5 s' });
  });

  it('is by the second alone for work on a clip, which is as long as it is', () => {
    expect(clip({ base_cost_usd: 0.6, usd_per_second: 0.06, default_seconds: null })).toEqual({ rate: '$0.06 / s', note: 'of its source clip' });
  });

  it('is for its length where another costs something else', () => {
    expect(clip({ base_cost_usd: 0.3, usd_per_second: null, default_seconds: 5 })).toEqual({ rate: '$0.30 for 5 s', note: 'varies with the length' });
  });

  it('is by the clip where the length changes nothing, and by the request for the rest', () => {
    expect(clip({ base_cost_usd: 0.3 })).toEqual({ rate: '$0.30 / clip', note: '' });
    expect(priceOf(model('fal/flux', { pricing: { base_cost_usd: 0.2113536 } }))).toEqual({ rate: '$0.2113536 / request', note: '' });
    expect(priceOf(model('meshy/meshy-6', { media_type: 'model3d', pricing: { base_cost_usd: 0.4 } }))).toEqual({ rate: '$0.40 / request', note: '' });
  });

  it('is what is charged here: with what the gateway adds to its provider’s, by the second and for the whole', () => {
    expect(clip({ base_cost_usd: 7.38, usd_per_second: 0.246, default_seconds: 30, markup_percent: 20 })).toEqual({ rate: '$0.2952 / s', note: '$8.856 for 30 s' });
    expect(clip({ base_cost_usd: 0.3, usd_per_second: null, default_seconds: 5, markup_percent: 10 })).toEqual({ rate: '$0.33 for 5 s', note: 'varies with the length' });
    expect(priceOf(model('fal/flux', { pricing: { base_cost_usd: 0.04, markup_percent: 12.5 } }))).toEqual({ rate: '$0.045 / request', note: '' });
    expect(priceOf(model('fal/flux', { pricing: { base_cost_usd: 0.04, markup_percent: null } }))?.rate).toBe('$0.04 / request');
  });

  it('is the provider’s own beside it only where the two differ', () => {
    expect(providersPrice(model('fal/kling', { media_type: 'video', pricing: { base_cost_usd: 7.38, usd_per_second: 0.246, default_seconds: 30, markup_percent: 20 } }))).toBe('$0.246 / s');
    expect(providersPrice(model('fal/flux', { pricing: { base_cost_usd: 0.04, markup_percent: 12.5 } }))).toBe('$0.04 / request');
    for (const pricing of [{ base_cost_usd: 0.04 }, { base_cost_usd: 0.04, markup_percent: 0 }, null]) expect(providersPrice(model('fal/flux', { pricing }))).toBe('');
  });

  it('is not known for a model that has none, which is listed after all that have one', () => {
    expect(priceOf(model('my/own', { pricing: null }))).toBeNull();
    const by = (pricing: object | null) => rateOf(model('my/own', { media_type: 'video', pricing }));
    expect([by({ base_cost_usd: 7.38, usd_per_second: 0.246, default_seconds: 30 }), by({ base_cost_usd: 0.3 }), by(null)]).toEqual([0.246, 0.3, Infinity]);
  });
});
