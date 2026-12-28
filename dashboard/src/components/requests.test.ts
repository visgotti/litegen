import { describe, expect, it } from 'vitest';
import type { ApiKeyInfo } from '@litegen/sdk';
import type { RequestRow } from '../reads';
import { keyChoices, madeBy, mediaName } from './requests';

const row = (over: Partial<RequestRow>) => ({ key_id: null, key_name: null, user_id: null, user_email: null, ...over }) as RequestRow;

describe('whose a request was', () => {
  it('is said by the key it was made with, else by the person who was signed in', () => {
    expect(madeBy(row({ key_id: 'k1', key_name: 'iOS app', user_id: 'u1', user_email: 'mia@example.com' }))).toBe('iOS app');
    expect(madeBy(row({ user_id: 'u1', user_email: 'mia@example.com' }))).toBe('mia@example.com');
    expect(madeBy(row({}))).toBe('master key');
  });

  it('is the beginning of the id where there is no name: of what is gone, or not the reader’s to know', () => {
    expect(madeBy(row({ key_id: '362a475a-e782-441a-a438-f173d041a0b4' }))).toBe('key 362a475a…');
    expect(madeBy(row({ user_id: '9072c56c-50cc-4961-8150-13d0a621081f' }))).toBe('person 9072c56c…');
  });
});

describe('what a key is chosen by', () => {
  const key = (id: string, name: string, status = 'active') => ({ id, name, status, public_id: `pk_live_${id}` }) as ApiKeyInfo;
  it('is its name, in order, and its id beside it where two have the same', () => {
    expect(keyChoices([key('3', 'web'), key('1', 'batch'), key('2', 'web'), key('4', 'Android')])).toEqual([
      { value: '4', label: 'Android' }, { value: '1', label: 'batch' }, { value: '3', label: 'web (pk_live_3)' }, { value: '2', label: 'web (pk_live_2)' },
    ]);
  });

  it('comes after the others once it is revoked, whose requests are still there', () => {
    expect(keyChoices([key('1', 'a', 'revoked'), key('2', 'b')])).toEqual([{ value: '2', label: 'b' }, { value: '1', label: 'a (revoked)' }]);
  });
});

it('a 3D model is called one', () => {
  expect(['image', 'video', 'model3d'].map(mediaName)).toEqual(['image', 'video', '3D']);
});
