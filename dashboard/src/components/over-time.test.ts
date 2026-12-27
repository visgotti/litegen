import { describe, expect, it } from 'vitest';
import type { SpendReportRow } from '@litegen/sdk';
import { overTime, spanBetween, spanOf, ticksTo } from './over-time';

const row = (group: string | null, cost_usd: number, requests = 1, failed_requests = 0) => ({ group, cost_usd, requests, failed_requests }) as SpendReportRow;
const now = new Date('2026-12-23T14:20:00Z');

describe('the span of the charts over time', () => {
  it('is a day by the hour, months by the day, a year by the week: never more bars than one can tell apart', () => {
    const cut = (days: number) => { const { unit, groupBy, from, count } = spanOf(days, now); return [unit, groupBy, from, count]; };
    expect(cut(1)).toEqual(['hour', 'hour', '2026-12-22T15:00:00.000Z', 24]);
    expect(cut(7)).toEqual(['day', 'day', '2026-12-17T00:00:00.000Z', 7]);
    expect(cut(30)).toEqual(['day', 'day', '2026-11-24T00:00:00.000Z', 30]);
    expect(cut(90)).toEqual(['day', 'day', '2026-09-25T00:00:00.000Z', 90]);
    expect(cut(365)).toEqual(['week', 'day', '2025-12-25T00:00:00.000Z', 52]);
  });

  it('is every day from one to another, by the week where they are many', () => {
    const cut = (first: string, last: string) => { const { unit, from, count } = spanBetween(first, last); return [unit, from.slice(0, 10), count]; };
    expect(cut('2026-12-01', '2026-12-31')).toEqual(['day', '2026-12-01', 31]);
    expect(cut('2026-12-05', '2026-12-05')).toEqual(['day', '2026-12-05', 1]);
    // Half a year: the first week begins before it, so that no day of it is left out.
    expect(cut('2026-07-01', '2026-12-31')).toEqual(['week', '2026-06-26', 27]);
    expect(spanBetween('2016-01-01', '2026-12-31').count).toBeLessThanOrEqual(104);
  });

  it('has a bar for every hour, in order, each with its own requests and charges only', () => {
    const hours = overTime([row('2026-12-22T15:00:00Z', 0.00033), row('2026-12-23T14:00:00Z', 2, 3, 1), row('2026-12-23T14:00:00Z', 0.5)], spanOf(1, now));
    expect(hours[0]).toMatchObject({ requests: 1, failed: 0, cost: 0.00033 });
    expect(hours[23]).toMatchObject({ requests: 4, failed: 1, cost: 2.5 });
    expect(hours.slice(1, 23).every(h => h.requests === 0 && h.cost === 0)).toBe(true);
  });

  it('leaves out what is older, and a row that names no hour', () => {
    const hours = overTime([row('2026-12-21T14:00:00Z', 9), row('2026-12-22T14:00:00Z', 9), row(null, 9)], spanOf(1, now));
    expect(hours.reduce((sum, h) => sum + h.cost, 0)).toBe(0);
  });

  it('names a day as the report does, in UTC, wherever one reads it', () => {
    const days = overTime([row('2026-12-22', 1)], spanOf(7, now));
    expect(days.map(d => d.from)).toEqual(['2026-12-17', '2026-12-18', '2026-12-19', '2026-12-20', '2026-12-21', '2026-12-22', '2026-12-23']);
    expect(days[5]).toMatchObject({ from: '2026-12-22', to: '2026-12-22', cost: 1 });
    expect(days[5].label).toMatch(/\b22\b/);
  });

  it('adds the days of a week up, the last one ending today', () => {
    const weeks = overTime([row('2026-12-16', 4), row('2026-12-17', 1, 2), row('2026-12-23', 2, 3, 1)], spanOf(365, now));
    expect(weeks.at(-1)).toMatchObject({ from: '2026-12-17', to: '2026-12-23', requests: 5, failed: 1, cost: 3 });
    expect(weeks.at(-2)).toMatchObject({ from: '2026-12-10', to: '2026-12-16', cost: 4 });
  });
});

describe('the lines behind the bars', () => {
  it('stand at round numbers, the last at the highest bar or above it', () => {
    expect(ticksTo(230)).toEqual([0, 100, 200, 300]);
    expect(ticksTo(130.275)).toEqual([0, 50, 100, 150]);
    expect(ticksTo(0.00099)).toEqual([0, 0.0005, 0.001]);
    expect(ticksTo(0.3)).toEqual([0, 0.1, 0.2, 0.3]);
    expect(ticksTo(0)).toEqual([0]);
  });

  it('count whole requests', () => {
    expect(ticksTo(1, true)).toEqual([0, 1]);
    expect(ticksTo(7, true)).toEqual([0, 5, 10]);
    expect(ticksTo(3, true)).toEqual([0, 1, 2, 3]);
  });
});
