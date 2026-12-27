import { describe, expect, it } from 'vitest';
import type { ModelPool } from './model-pool';
import { overNewest, poolOverNewest, same } from './over-newest';

// Two tabs with one form open. A save used to send every field as its own tab
// had read it, and so put back what the other had saved: a budget of $0 was
// $50 again, and private files were public. This is the form shown instead.

const read = { budget: '50', rpm: '', files: { mode: '', days: '' }, allowed: ['a', 'b'] as string[] | null };

describe('a form over what somebody else saved', () => {
  it('changes only what was changed in it', () => {
    const now = { budget: '0', rpm: '', files: { mode: 'private', days: '' }, allowed: ['a'] };
    expect(overNewest(now, read, { ...read, rpm: '60', files: { mode: '', days: '30' } }))
      .toEqual({ budget: '0', rpm: '60', files: { mode: 'private', days: '30' }, allowed: ['a'] });
    expect(overNewest(now, read, read), 'nothing was').toEqual(now);
  });

  it('counts for a field that both changed, emptied ones too', () => {
    const now = { ...read, budget: '0', rpm: '5' };
    expect(overNewest(now, read, { ...read, budget: '9' }).budget).toBe('9');
    expect(overNewest(now, read, { ...read, budget: '' }).budget).toBe('');
    expect(overNewest({ ...read, budget: '' }, read, { ...read, rpm: '1' })).toEqual({ ...read, budget: '', rpm: '1' });
  });

  it('adds and takes away what was ticked in it, and leaves the other’s ticks', () => {
    const ticks = (now: string[] | null, typed: string[] | null) => overNewest({ ...read, allowed: now }, read, { ...read, allowed: typed }).allowed;
    expect(ticks(['a'], ['a', 'b', 'c']), 'one added here, one taken away there').toEqual(['a', 'c']);
    expect(ticks(['a', 'b', 'd'], ['b'])).toEqual(['b', 'd']);
    expect(ticks(['a'], null), 'no list at all is not a list').toBeNull();
    expect(ticks(null, ['a'])).toEqual(['a']);
  });
});

// The server gives a model's params in another order after every start, and the
// page took that for somebody else's save.
describe('what was saved meanwhile', () => {
  it('is no other for the order its fields come in', () => {
    const read = { id: 'a/b', params: { steps: { min: 1, max: 9 }, size: { values: ['1:1', '4:3'] } } };
    expect(same({ params: { size: { values: ['1:1', '4:3'] }, steps: { max: 9, min: 1 } }, id: 'a/b' }, read)).toBe(true);
    expect(same({ ...read, params: { ...read.params, size: { values: ['4:3', '1:1'] } } }, read), 'a list has an order').toBe(false);
    expect(same({ ...read, params: { steps: read.params.steps } }, read)).toBe(false);
  });
});

describe('the models that may be used', () => {
  const all: ModelPool = { mode: 'all', models: [] };
  const only = (...models: string[]): ModelPool => ({ mode: 'select', models });

  it('are each one’s ticks', () => {
    expect(poolOverNewest(only('a', 'b'), only('a', 'b', 'c'), only('b', 'c'))).toEqual(only('b'));
    expect(poolOverNewest(only('a'), only('a', 'b'), only('a', 'b', 'c'))).toEqual(only('a', 'c'));
  });

  it('have no ticks to tell apart where every model comes into it', () => {
    expect(poolOverNewest(only('b'), all, only('a'))).toBeUndefined();
    expect(poolOverNewest(only('a'), only('a', 'b'), all)).toBeUndefined();
    expect(poolOverNewest(all, only('a', 'b'), only('a'))).toBeUndefined();
  });
});
