import { describe, expect, it } from 'vitest';
import type { SpendReportRow } from '@litegen/sdk';
import { hourText } from '../dates';
import { filterOf, isoDay, labelOf, nextGroup, organizationOf, rangesOf, reportCsv, rowId, timesOf, withinDays } from './spend-data';

const row = (group: string | null, name: string | null = null, more: Partial<SpendReportRow> = {}) => ({ group, name, requests: 4, failed_requests: 1, cost_usd: 10, ...more }) as SpendReportRow;

describe('what a row of the report is called', () => {
  it('is its name where it has one, with an end user’s id beside it, since that is what one searches by', () => {
    expect(labelOf('key', row('k1', 'iOS app'))).toBe('iOS app');
    expect(labelOf('user', row('u1', 'mia@example.com'))).toBe('mia@example.com');
    expect(labelOf('end_user', row('cust_1', 'Jane & Co'))).toBe('cust_1 (Jane & Co)');
    expect(labelOf('model', row('openai/gpt-image-1.5'))).toBe('openai/gpt-image-1.5');
  });

  it('is written as everywhere else: a day of the report’s calendar, an hour by one’s own clock, a 3D model as 3D', () => {
    expect(labelOf('day', row('2025-12-26'), 'en-US')).toBe('Dec 26, 2025');
    const hour = new Date(2025, 11, 26, 10);
    expect(labelOf('hour', row(hour.toISOString()), 'en-US')).toBe('Dec 26, 2025, 10:00 AM');
    expect(labelOf('media_type', row('model3d'))).toBe('3D');
    expect(labelOf('media_type', row('image'))).toBe('image');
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

  it('is told from the one of applications that were deleted, of whose requests only the sums are left', () => {
    for (const by of ['hour', 'app', 'key', 'user', 'end_user', 'tag'] as const) expect(labelOf(by, row(null, null, { deleted: true })), by).toBe('deleted applications');
    const [none, gone] = [row(null), row(null, null, { deleted: true })];
    expect(rowId(none)).not.toBe(rowId(gone));
  });

  it('names an organization that was deleted by its id: there is nothing else of it', () => {
    expect(labelOf('org', row('c60ef337-1dc3-4d50-b4bc-8624c34057e1'))).toBe('a deleted organization (c60ef337…)');
    expect(labelOf('org', row('c60ef337-1dc3-4d50-b4bc-8624c34057e1', 'Acme'))).toBe('Acme');
  });
});

describe('a row of the report over every organization', () => {
  const [acme, blue] = [{ org_id: 'o1', org_name: 'Acme' }, { org_id: 'o2', org_name: 'Blue Door' }];

  it('is one organization’s, and says whose', () => {
    expect(organizationOf(row('42', null, acme))).toBe('Acme');
    expect(organizationOf(row(null, null, { org_id: 'c60ef337-1dc3', deleted: true }))).toBe('a deleted organization (c60ef337…)');
    expect(organizationOf(row('42')), 'a report of one organization says it above').toBe('');
    // Two customers may have an end user of the same id.
    expect(rowId(row('42', null, acme))).not.toBe(rowId(row('42', null, blue)));
  });

  it('is asked for alone in its organization', () => {
    expect(filterOf('end_user', row('42', null, blue))).toEqual({ org_id: 'o2', end_user: '42' });
    expect(filterOf('app', row('a1', 'Default', acme))).toEqual({ org_id: 'o1', app_id: 'a1' });
  });
});

describe('a press on a row', () => {
  it('asks for that one', () => {
    expect(filterOf('key', row('k1'))).toEqual({ key_id: 'k1' });
    expect(filterOf('day', row('2026-12-26'))).toEqual({ from: '2026-12-26', to: '2026-12-26' });
    expect(filterOf('media_type', row('image')), 'the report can’t be asked for one type').toBeNull();
    expect(filterOf('key', row(null)), 'nor for those that have none').toBeNull();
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
    // Where semicolons part the cells, as in much of Europe, one begins behind each of them.
    expect(reportCsv('tag', [row('a;=1+1;@x')]).split('\r\n')[1]).toBe("a;'=1+1;'@x,,4,1,10");
    expect(reportCsv('tag', [row('a-b=c')]).split('\r\n')[1], 'what stands within a cell is none').toBe('a-b=c,,4,1,10');
  });

  it('says whose each row is over every organization, and which came from deleted applications', () => {
    const lines = (rows: SpendReportRow[]) => reportCsv('app', rows).trim().split('\r\n');
    expect(lines([row('a1', 'Default', { org_id: 'o1', org_name: 'Acme' }), row('a2', 'Default', { org_id: 'o2', org_name: 'Blue, Door' }), row(null, null, { org_id: 'o3', deleted: true })])).toEqual([
      'app,name,org_id,org_name,requests,failed_requests,cost_usd', 'a1,Default,o1,Acme,4,1,10', 'a2,Default,o2,"Blue, Door",4,1,10', ',deleted applications,o3,,4,1,10']);
    expect(lines([row('a1', 'Shop'), row(null, null, { deleted: true })])).toEqual(['app,name,requests,failed_requests,cost_usd', 'a1,Shop,4,1,10', ',deleted applications,4,1,10']);
  });
});

describe('a time that is less than whole days', () => {
  const now = new Date('2026-12-28T12:00:00Z');
  const hour = { from: '2026-12-26T09:00:00.000Z', to: '2026-12-26T09:59:59.999Z' };

  it('is what an hour’s row or bar asks for', () => {
    expect(filterOf('hour', { group: '2026-12-26T09:00:00Z', org_id: null })).toEqual(hour);
  });

  it('is said beside the fields, which have days alone', () => {
    const at = (iso: string) => hourText(iso, now, 'en-US');
    expect(timesOf(hour, now, 'en-US')).toEqual({ label: 'Hour', text: at(hour.from) });
    expect(timesOf({ from: hour.from, to: '2026-12-27' }, now, 'en-US')).toEqual({ label: 'Since', text: at(hour.from) });
    expect(timesOf({ from: '2026-12-20', to: hour.to }, now, 'en-US')).toEqual({ label: 'Until', text: at(hour.to) });
    expect(timesOf({ from: hour.from, to: '2026-12-26T17:29:59.999Z' }, now, 'en-US')).toEqual({ label: 'Time', text: `${at(hour.from)} – ${at('2026-12-26T17:29:59.999Z')}` });
    expect(timesOf({ from: '2026-12-26', to: '2026-12-26' }, now)).toBeNull();
    expect(timesOf({ from: '', to: '' }, now)).toBeNull();
  });

  it('stays what it is when one asks for a day that it is a part of', () => {
    expect(withinDays(hour, '2026-12-26', '2026-12-26')).toEqual(hour);
    expect(withinDays({ from: hour.from, to: '2027-01-05' }, '2026-12-26', '2026-12-26')).toEqual({ from: hour.from, to: '2026-12-26' });
    expect(withinDays({ from: hour.from, to: '2027-01-05' }, '2026-12-28', '2027-01-03')).toEqual({ from: '2026-12-28', to: '2027-01-03' });
    expect(withinDays({ from: '', to: '' }, '2026-12-28', '2026-12-28')).toEqual({ from: '2026-12-28', to: '2026-12-28' });
    // The first week that is drawn may begin before what is asked for, and has none of those days' requests.
    expect(withinDays({ from: '2026-12-03', to: '2026-12-31' }, '2026-11-30', '2026-12-06')).toEqual({ from: '2026-12-03', to: '2026-12-06' });
  });

  it('is asked on about by its hours, as a day is', () => {
    expect(nextGroup('model', { ...hour, model: 'm', key_id: 'k' })).toBe('hour');
  });
});
