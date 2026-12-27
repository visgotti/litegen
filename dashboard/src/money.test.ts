import { describe, expect, it } from 'vitest';
import { formatCost, formatPrice, formatTotal } from './money';

describe('formatPrice', () => {
  // website N3: a catalog price is shown exactly as the API serves it, with
  // what it buys: base_cost_usd is the vendor's price for the default request.
  it('prints every digit the price has, at least two, per request', () => {
    expect(formatPrice(0.2113536)).toBe('$0.2113536 / request');
    expect(formatPrice(0.1555555)).toBe('$0.1555555 / request');
    expect(formatPrice(0.04)).toBe('$0.04 / request');
    expect(formatPrice(3.2)).toBe('$3.20 / request');
    expect(formatPrice(0)).toBe('$0.00 / request');
  });

  it('keeps no binary noise as digits', () => {
    expect(formatPrice(0.1 * 3)).toBe('$0.30 / request');
  });
});

describe('formatCost', () => {
  // A quote or a charge as the server gave it: fal flux-2-klein at 256x256
  // is $0.00033, which three fixed decimals showed as "$0.000".
  it('prints a sub-cent amount with every digit it has', () => {
    expect(formatCost(0.00033)).toBe('$0.00033');
    expect(formatCost(0.005)).toBe('$0.005');
  });

  it('prints at least two decimals', () => {
    expect(formatCost(5)).toBe('$5.00');
    expect(formatCost(0.1)).toBe('$0.10');
    expect(formatCost(0)).toBe('$0.00');
  });

  it('keeps no binary noise of a sum or product as digits', () => {
    // Compare's preview multiplies a quote by N and adds the models up.
    expect(formatCost(0.00033 * 3)).toBe('$0.00099');
    expect(formatCost(0.1 + 0.2)).toBe('$0.30');
  });

  it('keeps none of a large sum either: a double has some fifteen digits in all, not behind the point', () => {
    // As /v1/spend/report adds up seven thousand charges.
    expect(formatCost(3878.4250000000006)).toBe('$3878.425');
    expect(formatCost(3807.914999999999)).toBe('$3807.915');
    expect(formatCost(1727.1600000000017)).toBe('$1727.16');
    expect(formatCost(123456.789)).toBe('$123456.789');
  });
});

describe('formatTotal', () => {
  it('shows a sum to the cent, with its thousands apart', () => {
    expect(formatTotal(3878.4250000000006)).toBe('$3,878.43');
    expect(formatTotal(1234567.891)).toBe('$1,234,567.89');
    expect(formatTotal(25)).toBe('$25.00');
  });

  it('shows all of a sum below a dollar, where a cent is much of it', () => {
    expect(formatTotal(0.0354)).toBe('$0.0354');
    expect(formatTotal(0.00033)).toBe('$0.00033');
    expect(formatTotal(0.1 * 3)).toBe('$0.30');
    expect(formatTotal(0)).toBe('$0.00');
  });
});
