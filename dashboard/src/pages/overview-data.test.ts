import { describe, expect, it } from 'vitest';
import type { ApiKeyInfo } from '@litegen/sdk';
import { budgetsByShare, mostUsed, successRate } from './overview-data';

// The Overview's figures: what the server counted, as the rows the page draws.

describe('the success rate', () => {
  it('is of the requests that completed or failed, and nothing before one has', () => {
    expect(successRate({ successful_requests: 3, failed_requests: 1 })).toBe('75%');
    expect(successRate({ successful_requests: 2, failed_requests: 0 })).toBe('100%');
    expect(successRate({ successful_requests: 0, failed_requests: 2 })).toBe('0%');
    expect(successRate({ successful_requests: 0, failed_requests: 0 })).toBe('—');
  });
});

describe('the models used most', () => {
  const used = (n: number) => Array.from({ length: n }, (_, i) => ({ model: `m${i}`, requests: 100 - i, cost_usd: i, avg_latency_ms: 10 }));
  it('are eight, and what is left of all requests under one name', () => {
    const { named, others } = mostUsed({ models_used: used(12), total_requests: 1000, total_cost_usd: 70 });
    expect(named.map(m => m.model)).toEqual(['m0', 'm1', 'm2', 'm3', 'm4', 'm5', 'm6', 'm7']);
    // The server names twenty at most: the rest is counted from the totals, not from the list.
    expect(others).toEqual({ requests: 1000 - (100 * 8 - 28), cost_usd: 70 - 28 });
  });

  it('are all of them while there are nine: one more line is no longer than "others"', () => {
    const nine = used(9);
    const { named, others } = mostUsed({ models_used: nine, total_requests: nine.reduce((n, m) => n + m.requests, 0), total_cost_usd: 36 });
    expect([named.length, others]).toEqual([9, null]);
  });
});

describe('the keys’ budgets', () => {
  const key = (name: string, tokens_used: number, token_quota: number | null, more: object = {}) => ({ name, tokens_used, token_quota, limits: null, status: 'active', is_active: true, ...more }) as ApiKeyInfo;
  it('come with the one nearest its end first, and only of keys that work and have one', () => {
    const rows = budgetsByShare([key('a tenth', 5, 50), key('over', 388, 200), key('none', 9, null), key('closed', 1, 0), key('gone', 9, 9, { status: 'revoked', is_active: false }), key('just over', 52, 50)]);
    expect(rows.map(r => r.key.name)).toEqual(['closed', 'over', 'just over', 'a tenth']);
  });

  it('are quotas and budgets for a while alike', () => {
    const limits = { spend_usd: 19, max_budget_usd: 20, budget_duration: '1w' };
    const rows = budgetsByShare([key('half', 25, 50), key('this week', 900, null, { limits })]);
    expect(rows.map(r => [r.key.name, r.budget.spend_usd, r.budget.max_budget_usd])).toEqual([['this week', 19, 20], ['half', 25, 50]]);
  });
});
