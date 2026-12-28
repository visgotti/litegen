import { describe, expect, it } from 'vitest';
import { agoText, calendarDay, inText, lengthText, localInstant, rangeEnd, rangeStart, toLocalField, tookText, whenText } from './dates';

// Written against the zone the tests run in, whichever it is: what is typed
// is local, what is sent is the same moment named in UTC.

describe('dates typed in a filter or a form', () => {
  it('are whole local days', () => {
    expect(rangeStart('2026-12-01')).toBe(new Date(2026, 11, 1).toISOString());
    expect(rangeEnd('2026-12-01')).toBe(new Date(2026, 11, 1, 23, 59, 59, 999).toISOString());
    expect(rangeStart('2026-12-01')).toMatch(/Z$/);
  });

  it('are the minute, once a time stands beside the day: up to its end', () => {
    expect(rangeStart('2026-12-01T09:05')).toBe(new Date(2026, 11, 1, 9, 5).toISOString());
    expect(rangeEnd('2026-12-01T09:05')).toBe(new Date(2026, 11, 1, 9, 5, 59, 999).toISOString());
  });

  it('are the moment typed, there and back', () => {
    expect(localInstant('2026-12-01T10:00')).toBe(new Date(2026, 11, 1, 10).toISOString());
    expect(toLocalField(localInstant('2027-03-01T09:30'))).toBe('2027-03-01T09:30');
  });

  it('are nothing when blank or not a date (an address typed by hand)', () => {
    for (const read of [rangeStart, rangeEnd, localInstant]) {
      expect(read('')).toBeUndefined();
      expect(read('yesterday')).toBeUndefined();
    }
    expect(toLocalField(null)).toBe('');
    expect(toLocalField('soon')).toBe('');
  });
});

describe('how long something took', () => {
  it('is said in the unit one reads it in', () => {
    const said: Array<[number, string]> = [
      [0, '0 ms'], [423.4, '423 ms'], [999.6, '1.0 s'], [3187, '3.2 s'], [9_960, '10 s'], [13_845, '14 s'], [49_063, '49 s'],
      [59_600, '1 min'], [130_629, '2 min 11 s'], [482_286, '8 min 2 s'], [3_600_000, '1 h'], [3_930_000, '1 h 6 min'],
    ];
    expect(said.map(([ms]) => tookText(ms))).toEqual(said.map(([, text]) => text));
  });
});

describe('when something was', () => {
  const now = new Date(2026, 11, 27, 12);
  it('names the year only when it is another one', () => {
    expect(whenText(new Date(2026, 11, 26, 9, 5, 3).toISOString(), now, 'en-US')).toBe('Dec 26, 9:05:03 AM');
    expect(whenText(new Date(2025, 11, 26, 9, 5, 3).toISOString(), now, 'en-US')).toBe('Dec 26, 2025, 9:05:03 AM');
  });

  it('is said as long ago as it was, and by its day after a month', () => {
    const ago = (seconds: number) => agoText(new Date(now.getTime() - seconds * 1000).toISOString(), now, 'en-US');
    expect([20, 60, 59 * 60, 3 * 3600, 30 * 3600, 5 * 86_400].map(ago)).toEqual(['just now', '1 min ago', '59 min ago', '3 h ago', '1 day ago', '5 days ago']);
    expect(ago(60 * 86_400)).toBe('Oct 28');
    expect(ago(-5), 'a clock a little ahead of this one').toBe('just now');
  });

  it('is as far ahead as it is, for what is to come, in the same words', () => {
    const ahead = (seconds: number) => inText(new Date(now.getTime() + seconds * 1000).toISOString(), now);
    expect([-60, 0, 20, 59 * 60, 3 * 3600, 30 * 3600, 30 * 86_400 + 82_800].map(ahead)).toEqual(['now', 'now', 'in 1 min', 'in 59 min', 'in 3 h', 'in 1 day', 'in 30 days']);
  });

  it('is a day of the calendar where it has no time: the same one in every time zone', () => {
    expect(calendarDay('2026-12-26', now, 'en-US')).toBe('Dec 26');
    expect(calendarDay('2027-01-31', now, 'en-US')).toBe('Jan 31, 2027');
  });
});

describe('a length somebody set', () => {
  it('is said in the largest unit that says it exactly', () => {
    expect([90, 600, 3600, 5400, 86_400, 604_800].map(lengthText)).toEqual(['90 s', '10 min', '1 h', '90 min', '1 day', '7 days']);
  });
});
