import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import ResultFacts from './ResultFacts';

const said = (facts: Parameters<typeof ResultFacts>[0]) => renderToStaticMarkup(createElement(ResultFacts, facts)).replace(/<[^>]+>/g, '');

describe('what is said of a result', () => {
  it('is one line: what it cost, how long it took, its seed, and until when its files are kept', () => {
    expect(said({ costUsd: 0.04, tookMs: 4200, seed: 7, keptUntil: '2020-01-03T10:00:00Z' })).toBe('$0.04 · 4.2 s · seed 7 · kept until Jan 3, 2020');
    expect(said({ costUsd: 0, tookMs: 900 })).toBe('$0.00 · 900 ms');
    expect(said({ keptUntil: '2020-01-03T10:00:00Z' })).toBe('kept until Jan 3, 2020');
  });

  it('is nothing where nothing is known, and no word on files that stay', () => {
    expect(said({})).toBe('');
    expect(said({ costUsd: null, keptUntil: null })).toBe('');
  });
});
