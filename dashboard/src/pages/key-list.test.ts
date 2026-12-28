import { describe, expect, it } from 'vitest';
import type { ApiKeyInfo } from '@litegen/sdk';
import { keysFound } from './key-list';

const key = (name: string, over: Partial<ApiKeyInfo> = {}) => ({ name, status: 'active', public_id: `pk_live_${name.length}`, prefix: 'sk_live_ab12cd34', ...over }) as ApiKeyInfo;

describe('the keys one looks for', () => {
  const keys = [
    key('iOS app', { public_id: 'pk_live_998718a55a87', owner: { user_id: 'u1', email: 'mia@example.com' } }),
    key('Nightly batch', { status: 'blocked' }),
    key('Old iOS app', { status: 'revoked' }),
  ];
  const names = (typed: string, revoked = false) => keysFound(keys, typed, revoked).shown.map(k => k.name);

  it('are found by name, by id, by the beginning of a secret somebody found, and by whose they are', () => {
    expect(names('ios')).toEqual(['iOS app']);
    expect(names(' 998718A ')).toEqual(['iOS app']);
    expect(names('sk_live_ab12')).toEqual(['iOS app', 'Nightly batch']);
    expect(names('mia@')).toEqual(['iOS app']);
    expect(names('android')).toEqual([]);
  });

  it('are the ones in use, a blocked one among them; revoked ones are counted, and shown when asked for', () => {
    expect(keysFound(keys, '', false)).toEqual({ shown: keys.slice(0, 2), hidden: 1 });
    expect(keysFound(keys, 'old', false)).toEqual({ shown: [], hidden: 1 });
    expect(keysFound(keys, 'ios', true)).toEqual({ shown: [keys[0], keys[2]], hidden: 0 });
  });
});
