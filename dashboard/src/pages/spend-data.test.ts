import { describe, expect, it } from 'vitest';
import type { SpendRow } from '../reads';
import { filterOf, isoDay, labelOf, nextGroup, rangesOf, reportCsv } from './spend-data';

const row = (group: string | null, name: string | null = null, more: Partial<SpendRow> = {}) => ({ group, name, requests: 4, failed_requests: 1, cost_usd: 10, ...more }) as SpendRow;

describe('what a row of the report is called', () => {
  it('is its name where it has one, with an end user’s id beside it, since that is what one searches by', () => {
    expect(labelOf('key', row('k1', 'iOS app'))).toBe('iOS app');
    expect(labelOf('user', row('u1', 'mia@example.com'))).toBe('mia@example.com');
    expect(labelOf('end_user', row('cust_1', 'Jane & Co'))).toBe('cust_1 (Jane & Co)');
    expect(labelOf('model', row('openai/gpt-image-1.5'))).toBe('openai/gpt-image-1.5');
    expect(labelOf('hour', row('2026-12-26T10:00:00Z'))).toBe('2026-12-26 10:00');
  });

  it('is the beginning of its id where the name is gone or not the reader’s to know', () => {
    expect(labelOf('key', row('362a475a-e782-441a-a438-f173d041a0b4'))).toBe('key 362a475a…');
    expect(labelOf('user', row('9072c56c-50cc-4961-8150-13d0a621081f'))).toBe('person 9072c56c…');
    expect(labelOf('end_user', row('cust_1'))).toBe('cust_1');
  });

  it('says what it means that a request had none', () => {
    expect(labelOf('key', row(null))).toBe('no key: signed in, or the master key');
    expect(labelOf('end_user', row(null))).toBe('for no end user');
  });
});

describe('a press on a row', () => {
  it('asks for that one', () => {
    expect(filterOf('key', 'k1')).toEqual({ key_id: 'k1' });
    expect(filterOf('day', '2026-12-26')).toEqual({ from: '2026-12-26', to: '2026-12-26' });
    expect(filterOf('media_type', 'image'), 'the report can’t be asked for one type').toBeNull();
    expect(filterOf('hour', '2026-12-26T10:00:00Z'), 'nor for one hour of a day').toBeNull();
  });

  it('goes on to what one asks next: of a key by its models, of a model by who used it, then by the day', () => {
    expect(nextGroup('key', { key_id: 'k1' })).toBe('model');
    expect(nextGroup('model', { model: 'm1' })).toBe('key');
    expect(nextGroup('model', { model: 'm1', key_id: 'k1' })).toBe('day');
    expect(nextGroup('day', { from: '2026-12-26', to: '2026-12-26' })).toBe('model');
    expect(nextGroup('day', { from: '2026-12-26', to: '2026-12-26', model: 'm1', key_id: 'k1' }), 'one day is seen by its hours').toBe('hour');
    expect(nextGroup('org', { org_id: 'o1' })).toBe('model');
    expect(nextGroup('app', { app_id: 'a1' })).toBe('key');
  });
});

describe('the days of a report', () => {
  const now = new Date('2026-12-05T01:00:00Z');
  it('are counted in UTC, as the report counts them', () => {
    expect([isoDay(0, now), isoDay(30, now)]).toEqual(['2026-12-05', '2026-11-05']);
  });

  it('are offered as the ones people ask for', () => {
    expect(rangesOf(now)).toEqual([
      { label: 'Last 7 days', from: '2026-11-29', to: '2026-12-05' },
      { label: 'Last 30 days', from: '2026-11-06', to: '2026-12-05' },
      { label: 'This month', from: '2026-12-01', to: '2026-12-05' },
      { label: 'Last month', from: '2026-11-01', to: '2026-11-30' },
    ]);
    expect(rangesOf(new Date('2027-01-15T12:00:00Z')).at(-1)).toEqual({ label: 'Last month', from: '2026-12-01', to: '2026-12-31' });
  });
});

describe('the report as a file', () => {
  it('has a line for each group, its id and its name, and every digit of what it cost', () => {
    expect(reportCsv('key', [row('k1', 'iOS app', { cost_usd: 3878.4250000000006 }), row(null)])).toBe(
      'key,name,requests,failed_requests,cost_usd\r\nk1,iOS app,4,1,3878.425\r\n,,4,1,10\r\n');
  });

  it('quotes what a comma would cut, and leaves a spreadsheet no formula to run', () => {
    expect(reportCsv('end_user', [row('a,"b"', '=HYPERLINK("http://x")')]).split('\r\n')[1]).toBe('"a,""b""","\'=HYPERLINK(""http://x"")",4,1,10');
    expect(reportCsv('tag', [row('-1+1')]).split('\r\n')[1]).toBe("'-1+1,,4,1,10");
  });
});
