import { describe, expect, it } from 'vitest';
import type { ProviderConfigView } from '@litegen/sdk';
import { standingOf } from './vendor-check';

const view = (more: Partial<ProviderConfigView>): ProviderConfigView => ({
  name: 'openai', modalities: ['image'], active: true, enabled: true, has_secret: true, source: 'runtime', credentials_extra: {}, extra_header_names: [], model_mapping: {}, ...more,
});

describe('how the gateway stands with a vendor', () => {
  it('is what the vendor said of the key, once it was asked', () => {
    expect(standingOf(view({}))).toEqual({ text: 'active', tone: 'healthy' });
    expect(standingOf(view({}), { verdict: 'accepted', no_credit: false, message: 'x' })).toEqual({ text: 'key accepted', tone: 'healthy' });
    expect(standingOf(view({}), { verdict: 'refused', no_credit: false, message: 'x' })).toEqual({ text: 'key refused', tone: 'unhealthy' });
    expect(standingOf(view({}), { verdict: 'unknown', no_credit: false, message: 'x' })).toEqual({ text: 'not checked', tone: 'pending' });
  });

  it('is bad where the vendor takes the key and its account can’t pay: nothing is made on it', () => {
    expect(standingOf(view({}), { verdict: 'accepted', no_credit: true, message: 'x' })).toEqual({ text: 'no credit', tone: 'unhealthy' });
    expect(standingOf(view({}), { verdict: 'accepted', no_credit: false, message: 'x' })).toEqual({ text: 'key accepted', tone: 'healthy' });
  });

  it('is no failure where nobody set it up, or somebody switched it off', () => {
    expect(standingOf(view({ active: false, has_secret: false, source: 'none' }))).toEqual({ text: 'no key', tone: '' });
    expect(standingOf(view({ active: false, enabled: false }))).toEqual({ text: 'switched off', tone: '' });
    expect(standingOf(view({ active: false })), 'a key it can’t work with').toEqual({ text: 'not working', tone: 'unhealthy' });
  });

  it('is on or off for the test models, which have no key', () => {
    expect(standingOf(view({ name: 'mock', has_secret: false }), { verdict: 'accepted', no_credit: false, message: 'x' })).toEqual({ text: 'on', tone: 'healthy' });
    expect(standingOf(view({ name: 'mock', has_secret: false, active: false, source: 'none' }))).toEqual({ text: 'off', tone: '' });
  });
});
