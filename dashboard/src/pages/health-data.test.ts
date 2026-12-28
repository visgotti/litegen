import { describe, expect, it } from 'vitest';
import type { ProviderHealth } from '@litegen/sdk';
import { badgeOf, gatewaysChecks, latelyText, leftAloneText, rowIdOf } from './health-data';

describe('badgeOf', () => {
  it('is healthy only for a key that is taken, on an account that can pay', () => {
    expect(badgeOf({ key: 'accepted', no_credit: false })).toEqual({ tone: 'healthy', text: 'healthy' });
    expect(badgeOf({ key: 'accepted', no_credit: true })).toEqual({ tone: 'unhealthy', text: 'no credit' });
    expect(badgeOf({ key: 'refused', no_credit: false })).toEqual({ tone: 'unhealthy', text: 'key refused' });
  });

  it('says nothing of a key when the vendor could not be asked', () => {
    expect(badgeOf({ key: 'unknown', no_credit: false })).toEqual({ tone: 'pending', text: 'not checked' });
  });
});

describe('latelyText', () => {
  it('counts what failed of what there was', () => {
    expect(latelyText({ minutes: 15, requests: 1240, failed: 8 })).toBe('8 of 1,240 failed');
    expect(latelyText({ minutes: 15, requests: 1, failed: 1 })).toBe('1 of 1 failed');
    expect(latelyText({ minutes: 15, requests: 3, failed: 0 })).toBe('3 requests');
    expect(latelyText({ minutes: 15, requests: 1, failed: 0 })).toBe('1 request');
    expect(latelyText({ minutes: 15, requests: 0, failed: 0 })).toBe('no requests');
    expect(latelyText(null), 'the log could not be read').toBe('—');
  });
});

describe('leftAloneText', () => {
  it('says why, and for how long yet', () => {
    expect(leftAloneText({ why: 'busy', for_seconds: 40 })).toBe('left alone for 40 seconds: the provider is busy');
    expect(leftAloneText({ why: 'no_credit', for_seconds: 540 })).toBe('left alone for about 9 minutes: its account has no credit');
    expect(leftAloneText({ why: 'a reason of a newer server' as 'busy', for_seconds: 1 })).toBe('left alone for 1 second: a reason of a newer server');
  });
});

describe('a vendor with two kinds of keys', () => {
  // On a gateway of one organization, the key it saved under Providers has an entry beside the gateway's own.
  const entry = (whose: string | undefined, modality: string, message: string) => ({ provider: 'openai', whose, modality, key: whose === 'organization' ? 'refused' : 'accepted', no_credit: false, message }) as unknown as ProviderHealth;
  const [saved, own] = [entry('organization', 'image', 'Saved under Providers: refused'), entry('gateway', 'image', 'accepted')];

  it('has a row for each', () => {
    const rows = [saved, own, entry('gateway', 'video', 'accepted')].map(rowIdOf);
    expect(new Set(rows).size).toBe(3);
  });

  it('is told of under Gateway by the gateway’s own, in whatever order they come', () => {
    for (const providers of [[saved, own], [own, saved]]) expect(gatewaysChecks(providers).get('openai')).toEqual({ verdict: 'accepted', no_credit: false, message: 'accepted' });
    expect(gatewaysChecks([saved]).size, 'it has none there').toBe(0);
    expect(gatewaysChecks([entry(undefined, 'image', 'of an older server')]).get('openai')?.verdict).toBe('accepted');
  });
});
