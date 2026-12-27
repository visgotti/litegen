import { describe, expect, it } from 'vitest';
import { NO_ANSWERS, answered, failed, shown } from './load-state';

// Every page reads through `useLoad`. An answer shown under a question it does
// not answer is a wrong result: one filter's rows under another filter, one
// page of a list as the next one.

const rows = answered('page 1', ['a', 'b']);

describe('what a page shows', () => {
  it('is loading until the first answer, and nothing when it asks nothing', () => {
    expect(shown(NO_ANSWERS, 'page 1')).toEqual({ data: undefined, error: '', loading: true, pending: false });
    expect(shown(NO_ANSWERS, null)).toEqual({ data: undefined, error: '', loading: false, pending: false });
    expect(shown(rows, null).data).toBeUndefined();
  });

  it('is the answer to its question', () => {
    expect(shown(rows, 'page 1')).toEqual({ data: ['a', 'b'], error: '', loading: false, pending: false });
  });

  it('is the answer before, marked as such, while a new question is on its way', () => {
    expect(shown(rows, 'page 2')).toEqual({ data: ['a', 'b'], error: '', loading: false, pending: true });
  });

  it('keeps the answer when reading the same question again fails, beside why', () => {
    expect(shown(failed(rows, 'page 1', 'down'), 'page 1')).toEqual({ data: ['a', 'b'], error: 'down', loading: false, pending: false });
  });

  it('never shows one question’s answer beside another one’s failure', () => {
    expect(shown(failed(rows, 'page 2', 'down'), 'page 2')).toEqual({ data: undefined, error: 'down', loading: false, pending: false });
  });

  it('forgets the failure with the next answer, and does not carry it to the next question', () => {
    const down = failed(rows, 'page 2', 'down');
    expect(shown(answered('page 2', ['c']), 'page 2')).toEqual({ data: ['c'], error: '', loading: false, pending: false });
    expect(shown(down, 'page 3')).toEqual({ data: undefined, error: '', loading: true, pending: false });
  });

  it('keeps an empty or null answer as an answer', () => {
    expect(shown(answered('limits', null), 'limits')).toEqual({ data: null, error: '', loading: false, pending: false });
  });
});
