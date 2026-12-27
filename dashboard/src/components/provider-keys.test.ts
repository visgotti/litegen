import { describe, expect, it } from 'vitest';
import type { CredentialFieldSpec } from '@litegen/sdk';
import { blankRow, keyRows, settingsOf, type KeyRow } from './provider-keys';

// The Providers page's key form: a row that missed a field used to
// be dropped without a word, and the rest saved in place of the stored keys.

const ONE: CredentialFieldSpec[] = [{ key: 'key', label: 'API key', secret: true }];
const PAIR: CredentialFieldSpec[] = [
  { key: 'key_id', label: 'Access key ID', secret: false },
  { key: 'key_secret', label: 'Secret access key', secret: true },
  { key: 'region', label: 'Region', secret: false, optional: true },
];
const row = (values: Record<string, string>, weight = '1'): KeyRow => ({ values, weight });

describe('the keys to save', () => {
  it('are each row’s fields, trimmed, with its weight', () => {
    expect(keyRows(ONE, [row({ key: ' k1 ' }), row({ key: 'k2' }, '3')]).entries).toEqual([{ key: 'k1', weight: 1 }, { key: 'k2', weight: 3 }]);
    expect(keyRows(PAIR, [row({ key_id: 'a', key_secret: 'b' })]).entries).toEqual([{ key_id: 'a', key_secret: 'b', weight: 1 }]);
    expect(keyRows(ONE, [row({ key: 'k' }, '')]).entries, 'a blank weight is one share').toEqual([{ key: 'k', weight: 1 }]);
  });

  it('leave out a row nothing was typed in', () => {
    expect(keyRows(ONE, [row({ key: 'k1' }), blankRow()]).entries).toEqual([{ key: 'k1', weight: 1 }]);
  });
});

describe('a row that can’t be saved', () => {
  it('is pointed at, field by field, and nothing is sent', () => {
    const half = keyRows(PAIR, [row({ key_id: 'AKIA' })]);
    expect(half.entries).toBeUndefined();
    expect(half.error).toBe('Fill in Secret access key.');
    expect([...half.missing]).toEqual(['0:key_secret']);
    expect(keyRows(PAIR, [row({ key_id: 'a', key_secret: 'b' }), row({ key_secret: 'd' })]).error).toBe('Fill in Access key ID of key 2.');
  });

  it('is the first one when nothing at all was typed', () => {
    expect([...keyRows(PAIR, [blankRow(), blankRow()]).missing]).toEqual(['0:key_id', '0:key_secret']);
  });

  it('has a weight that is no whole number of at least 1', () => {
    for (const weight of ['0', '1.5', 'heavy']) expect(keyRows(ONE, [row({ key: 'k' }, weight)]).error, weight).toBe('Weight must be a whole number of at least 1.');
  });
});

describe('what stands beside the keys', () => {
  it('is sent as shown, trimmed, without what is blank or not asked for', () => {
    const settings: CredentialFieldSpec[] = [
      { key: 'region', label: 'Region', secret: false, optional: true },
      { key: 'workspace_id', label: 'Workspace ID', secret: false, optional: true },
    ];
    expect(settingsOf(settings, { region: ' cn-beijing ', workspace_id: '  ', note: 'x' })).toEqual({ region: 'cn-beijing' });
    expect(settingsOf([], { region: 'cn-beijing' })).toEqual({});
  });
});
