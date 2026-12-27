import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it, vi } from 'vitest';
import type { ParamSpec } from '@litegen/sdk';

vi.mock('../sdk-client', () => ({ client: {} }));
const { default: ParamField } = await import('./ParamField');

const drawn = (spec: object, more: object = {}) => renderToStaticMarkup(createElement(ParamField, {
  name: 'duration_seconds', spec: spec as ParamSpec, models: ['a', 'b'], totalSelected: 2, value: '', onChange: () => {}, ...more,
}));

describe('a parameter the chosen models have no value of in common', () => {
  it('is each model’s own to set, and says so', () => {
    const markup = drawn({ kind: 'int', values: [5, 10] }, { apart: true });
    expect(markup.match(/<option/g), 'nothing to choose that would be sent to some and not to others').toHaveLength(1);
    expect(markup).toMatch(/<select[^>]* disabled=""/);
    expect(markup).toContain('take no value in common');
  });

  it('is offered as ever where there is one', () => {
    expect(drawn({ kind: 'int', values: [5, 10] }).match(/<option/g)).toHaveLength(3);
  });
});

describe('a parameter that is on or off', () => {
  it('is no box where it is on for one model and off for another until somebody says', () => {
    const markup = drawn({ kind: 'bool', label: 'Audio' }, { mixed: true });
    expect([...markup.matchAll(/<option[^>]*>([^<]*)/g)].map(m => m[1])).toEqual(['Model default', 'on', 'off']);
    expect(drawn({ kind: 'bool', label: 'Audio' }, { mixed: true, value: false })).toMatch(/<option value="off" selected="">/);
  });

  it('has its box before its name', () => {
    const markup = drawn({ kind: 'bool', label: 'Loop' }, { totalSelected: 1, models: ['a'] });
    expect(markup.indexOf('type="checkbox"')).toBeLessThan(markup.indexOf('Loop'));
    expect(markup, 'one model: no word about which it is for').not.toContain('applies');
  });
});
