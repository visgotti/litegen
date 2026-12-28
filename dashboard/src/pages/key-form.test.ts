import { describe, expect, it } from 'vitest';
import type { ApiKeyInfo } from '@litegen/sdk';
import { NEW_KEY, formOfKey, keyChanges, newKeyBody } from './key-form';

const key = (over: Partial<ApiKeyInfo> = {}): ApiKeyInfo => ({
  id: 'k1', name: 'production', prefix: 'sk_live_ab', created_at: '2026-12-01T00:00:00Z', is_active: true, tokens_used: 0,
  token_quota: 100, rpm_limit: 60, scopes: 'generate,read', webhook_url: 'https://hooks.example.com/x', ...over,
} as ApiKeyInfo);

describe('making a key', () => {
  it('sends what was filled in, and leaves the rest to the server', () => {
    expect(newKeyBody({ ...NEW_KEY, name: ' prod ' })).toEqual({ name: 'prod', scopes: 'generate' });
    expect(newKeyBody({ ...NEW_KEY, name: 'prod', quota: '10', rpm: '60', scopes: 'generate, read', webhook: ' https://h.example ' }))
      .toEqual({ name: 'prod', token_quota: 10, rpm_limit: 60, scopes: 'generate, read', webhook_url: 'https://h.example' });
  });

  it('sends an expiry as the moment typed, in this browser’s time', () => {
    const when = '2027-03-01T09:30';
    expect(newKeyBody({ ...NEW_KEY, name: 'k', expires: when })).toMatchObject({ expires_at: new Date(when).toISOString() });
  });

  it('says a limit that is no number, instead of making a key without one', () => {
    expect(newKeyBody({ ...NEW_KEY, name: 'k', quota: 'ten' })).toBe('Quota must be a number.');
    expect(newKeyBody({ ...NEW_KEY, name: 'k', rpm: '1.5' })).toBe('Requests / minute must be a whole number.');
  });
});

describe('editing a key', () => {
  const shown = formOfKey(key());

  it('sends only what changed', () => {
    expect(keyChanges(shown, shown)).toBeNull();
    expect(keyChanges(shown, { ...shown, rpm: '120' })).toEqual({ rpm_limit: 120 });
    expect(keyChanges(shown, { ...shown, name: 'staging', scopes: 'read' })).toEqual({ name: 'staging', scopes: 'read' });
  });

  it('clears what was emptied', () => {
    expect(keyChanges(shown, { ...shown, quota: '', rpm: '', webhook: '' })).toEqual({ token_quota: null, rpm_limit: null, webhook_url: null });
    const lapsing = formOfKey(key({ expires_at: '2027-03-01T09:30:00Z' }));
    expect(keyChanges(lapsing, { ...lapsing, expires: '' })).toEqual({ expires_at: null });
  });

  it('leaves an expiry alone that was not touched, seconds and all', () => {
    const lapsing = formOfKey(key({ expires_at: '2027-03-01T09:30:41Z' }));
    expect(keyChanges(lapsing, { ...lapsing, rpm: '' })).toEqual({ rpm_limit: null });
  });

  it('says a limit that is no number', () => {
    expect(keyChanges(shown, { ...shown, quota: 'lots' })).toBe('Quota must be a number.');
  });
});
