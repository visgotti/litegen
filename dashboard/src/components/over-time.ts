// The bars of the charts over time, kept free of React so it is unit-tested.
import type { SpendReportRow } from '@litegen/sdk';

const HOUR = 3_600_000;
const DAY = 24 * HOUR;
/** More days than this are drawn by the week: no more bars than one can tell apart. */
const MOST_DAYS = 92;
const MOST_WEEKS = 104;

/** A time cut into bars of one length: whole hours or days, as the spend report counts them (in UTC). */
export interface Span {
  /** What one bar is. A `week` is seven days, or a few weeks of a very long time. */
  unit: 'hour' | 'day' | 'week';
  /** What the report is grouped by, and from when it is asked for. */
  groupBy: 'hour' | 'day';
  from: string;
  start: number;
  step: number;
  count: number;
}

const span = (unit: Span['unit'], end: number, step: number, count: number): Span => {
  const start = end - count * step;
  return { unit, groupBy: unit === 'hour' ? 'hour' : 'day', from: new Date(start).toISOString(), start, step, count };
};

/** The last `days` days, today with them, or the last 24 hours up to the one under way. */
export function spanOf(days: number, now: Date): Span {
  const upTo = (whole: number) => (Math.floor(now.getTime() / whole) + 1) * whole;
  return days <= 1 ? span('hour', upTo(HOUR), HOUR, 24) : daysUpTo(upTo(DAY), days);
}

/** From one day to another, both with it: `2026-12-01`. */
export function spanBetween(first: string, last: string): Span {
  const [start, end] = [Date.parse(first), Date.parse(last) + DAY];
  return daysUpTo(end, Math.max(1, Math.round((end - start) / DAY)), true);
}

/** One day by its hours. */
export const hoursOf = (day: string): Span => span('hour', Date.parse(day) + DAY, HOUR, 24);

/** `all`: every one of the days has a bar, if the first bar has to begin before them. */
function daysUpTo(end: number, days: number, all = false): Span {
  if (days <= MOST_DAYS) return span('day', end, DAY, days);
  const weeks = Math.ceil(days / 7 / MOST_WEEKS);
  return span('week', end, weeks * 7 * DAY, all ? Math.ceil(days / 7 / weeks) : Math.floor(days / 7 / weeks));
}

export interface Bar {
  /** From when to when: the hour's instants, or its first and its last day (`2026-12-26`). */
  from: string;
  to: string;
  label: string;
  requests: number;
  failed: number;
  cost: number;
}

const DAY_LABEL: Intl.DateTimeFormatOptions = { month: 'short', day: 'numeric', timeZone: 'UTC' };

/** The report's rows as bars, oldest first: when nobody asked for anything there is no row, and a bar of nothing. */
export function overTime(rows: readonly SpendReportRow[], { unit, start, step, count }: Span): Bar[] {
  const bars = Array.from({ length: count }, (_, i): Bar => {
    const [from, last] = [new Date(start + i * step), new Date(start + (i + 1) * step - 1)];
    const day = (at: Date) => at.toLocaleDateString(undefined, DAY_LABEL);
    return {
      from: unit === 'hour' ? from.toISOString() : from.toISOString().slice(0, 10),
      to: unit === 'hour' ? last.toISOString() : last.toISOString().slice(0, 10),
      label: unit === 'hour' ? from.toLocaleTimeString(undefined, { hour: 'numeric', minute: '2-digit' }) : unit === 'day' ? day(from) : `${day(from)} – ${day(last)}`,
      requests: 0, failed: 0, cost: 0,
    };
  });
  for (const row of rows) {
    const bar = bars[Math.floor((Date.parse(row.group ?? '') - start) / step)];
    if (!bar) continue;
    bar.requests += row.requests;
    bar.failed += row.failed_requests;
    bar.cost += row.cost_usd;
  }
  return bars;
}

/** Round numbers from nothing to `most` or just above it, for the lines behind the bars: some three of them. `whole`: of what is counted. */
export function ticksTo(most: number, whole = false): number[] {
  if (!(most > 0)) return [0];
  const least = Math.max(most / 3, whole ? 1 : 0);
  const tens = 10 ** Math.floor(Math.log10(least));
  // A little less will do: a third of 0.3 is a little more than 0.1.
  const step = [1, 2, 5, 10].map(n => n * tens).find(n => n >= least * 0.999)!;
  return Array.from({ length: Math.ceil((most / step) * 0.999) + 1 }, (_, i) => Number((i * step).toPrecision(12)));
}
