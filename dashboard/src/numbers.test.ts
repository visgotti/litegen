import { describe, expect, it } from 'vitest';
import { numberIn, shareText, wholeIn } from './numbers';

// What a number field sends. A value that is no number must never go out as
// null: the API reads null as "clear this".

describe('a number a person typed', () => {
  it('is the number, or null for a blank field', () => {
    expect(numberIn(' 2.5 ', 'Budget')).toBe(2.5);
    expect(numberIn('0', 'Budget')).toBe(0);
    expect(numberIn('  ', 'Budget')).toBeNull();
    expect(wholeIn('60', 'RPM limit')).toBe(60);
    expect(wholeIn('', 'RPM limit')).toBeNull();
  });

  it('is refused by name when it is none', () => {
    for (const typed of ['ten', '1,5', '5 USD', 'NaN', 'Infinity']) expect(numberIn(typed, 'Budget'), typed).toBe('Budget must be a number.');
    expect(wholeIn('1.5', 'RPM limit')).toBe('RPM limit must be a whole number.');
  });

  it('is refused outside its range, which it names', () => {
    expect(numberIn('-1', 'Budget', { min: 0 })).toBe('Budget must be a number of at least 0.');
    expect(wholeIn('9', 'Retries', { min: 0, max: 3 })).toBe('Retries must be a whole number from 0 to 3.');
    expect(wholeIn('3', 'Retries', { min: 0, max: 3 })).toBe(3);
    expect(wholeIn('59', 'Link life', { min: 60, max: 600 }, 'a whole number of seconds')).toBe('Link life must be a whole number of seconds from 60 to 600.');
  });
});

describe('a share', () => {
  it('is a percentage with one decimal, and never nothing when there is some', () => {
    expect(shareText(158, 3206)).toBe('4.9%');
    expect(shareText(1, 2)).toBe('50%');
    expect(shareText(1, 5000)).toBe('<0.1%');
    expect(shareText(4999, 5000)).toBe('>99.9%');
    expect(shareText(0, 20)).toBe('0%');
    expect(shareText(20, 20)).toBe('100%');
    expect(shareText(0, 0)).toBe('—');
  });
});
