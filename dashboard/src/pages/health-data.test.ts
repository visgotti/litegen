import { describe, expect, it } from 'vitest';
import { badgeOf, latelyText, leftAloneText } from './health-data';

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
    expect(leftAloneText({ why: 'busy', for_seconds: 40 })).toBe('left alone for 40 seconds: the vendor is busy');
    expect(leftAloneText({ why: 'no_credit', for_seconds: 540 })).toBe('left alone for about 9 minutes: its account has no credit');
    expect(leftAloneText({ why: 'a reason of a newer server', for_seconds: 1 })).toBe('left alone for 1 second: a reason of a newer server');
  });
});
