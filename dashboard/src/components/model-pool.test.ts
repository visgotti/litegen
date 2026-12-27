import { describe, expect, it } from 'vitest';
import { allows, samePool, ticked, withMode, type ModelPool } from './model-pool';

// Which models an organization may use. An empty list used to
// read as "none enabled" on the page and "everything" on the server.

const EVERY = ['a', 'b', 'c'];
const ALL: ModelPool = { mode: 'all', models: [] };
const only = (...models: string[]): ModelPool => ({ mode: 'select', models });

describe('what a pool allows', () => {
  it('is every model, or the listed ones, none included', () => {
    expect(EVERY.map(m => allows(ALL, m))).toEqual([true, true, true]);
    expect(EVERY.map(m => allows(only('b'), m))).toEqual([false, true, false]);
    expect(EVERY.map(m => allows(only(), m))).toEqual([false, false, false]);
  });
});

describe('changing one', () => {
  it('starts restricting from every model, so that alone takes nothing away', () => {
    expect(withMode(ALL, 'select', EVERY)).toEqual(only('a', 'b', 'c'));
    expect(withMode(only('a'), 'select', EVERY), 'already restricted').toEqual(only('a'));
  });

  it('opens it to every model, and finds the ticks again on the way back', () => {
    const opened = withMode(only('a'), 'all', EVERY);
    expect(samePool(opened, ALL)).toBe(true);
    expect(withMode(opened, 'select', EVERY)).toEqual(only('a'));
  });

  it('ticks and unticks models, and keeps the others', () => {
    expect(ticked(only('a'), ['b', 'c'], true)).toEqual(only('a', 'b', 'c'));
    expect(ticked(only('a', 'b'), ['b'], true), 'twice is once').toEqual(only('a', 'b'));
    expect(ticked(only('a', 'retired'), ['a'], false)).toEqual(only('retired'));
  });

  it('is a change only when it lets other models through', () => {
    expect(samePool(only('a', 'b'), only('b', 'a'))).toBe(true);
    expect(samePool(only('a'), only('a', 'b'))).toBe(false);
    expect(samePool(only(), only())).toBe(true);
    expect(samePool(ALL, only('a', 'b', 'c')), 'a model added later tells them apart').toBe(false);
    expect(samePool(ALL, { mode: 'all', models: ['left over'] })).toBe(true);
  });
});
