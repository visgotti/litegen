import { describe, expect, it } from 'vitest';
import type { ApiKeyInfo, EntityLimits } from '@litegen/sdk';
import { budgetOf, ownLimits, quotaOf, spentText } from './key-quota';

// A key's quota is a USD budget cap (`token_quota`, "USD budget cap") and
// what it has spent is USD too (`tokens_used`, "Running USD spent"): the pages
// show both as money. The wire names stay.

describe('a key’s quota', () => {
  it('is what the key spent of its cap, in dollars', () => {
    expect(spentText(quotaOf({ token_quota: 100, tokens_used: 0.00033 })!)).toBe('$0.00033 / $100.00');
    expect(spentText(quotaOf({ token_quota: 50, tokens_used: 0 })!)).toBe('$0.00 / $50.00');
  });

  it('is none for a key with no cap', () => {
    expect(quotaOf({ token_quota: null, tokens_used: 12 })).toBeNull();
    expect(quotaOf({ tokens_used: 0 })).toBeNull();
  });
});

describe('ownLimits', () => {
  it('is what a key is held to by itself, or nothing', () => {
    expect(ownLimits({ token_quota: 25, tokens_used: 0, rpm_limit: 600 })).toBe('$0.00 of its lifetime quota of $25.00 spent, 600 requests a minute');
    expect(ownLimits({ token_quota: null, tokens_used: 4, rpm_limit: 1 })).toBe('1 request a minute');
    expect(ownLimits({ tokens_used: 4 })).toBe('');
  });
});

describe('the budget of a key that ends its spending first', () => {
  const key = (tokens_used: number, token_quota: number | null, limits: Partial<EntityLimits> | null = null) => ({ tokens_used, token_quota, limits }) as ApiKeyInfo;
  const monthly = (spend_usd: number, max_budget_usd: number | null) => ({ spend_usd, max_budget_usd, budget_duration: '1mo', budget_reset_at: '2027-01-27T00:00:00Z' });

  it('is its quota, for all its life, or that of its limits, whichever has less left', () => {
    expect(budgetOf(key(24, 25))).toMatchObject({ spend_usd: 24, max_budget_usd: 25 });
    expect(budgetOf(key(500, null, monthly(5, 10)))).toMatchObject({ spend_usd: 5, max_budget_usd: 10, budget_reset_at: '2027-01-27T00:00:00Z' });
    expect(budgetOf(key(136, 5000, monthly(4, 20))), 'sixteen dollars this month, of thousands').toMatchObject({ spend_usd: 4, max_budget_usd: 20 });
    expect(budgetOf(key(24, 25, monthly(0, 10))), 'one dollar of its quota, whatever the month has').toMatchObject({ spend_usd: 24, max_budget_usd: 25 });
    expect(budgetOf(key(30, 25, monthly(0, 0))), 'both used up: the one furthest past').toMatchObject({ spend_usd: 30, max_budget_usd: 25 });
  });

  it('is none where nothing says how much it may spend', () => {
    expect(budgetOf(key(12, null))).toBeNull();
    expect(budgetOf(key(12, null, monthly(3, null)))).toBeNull();
  });
});
