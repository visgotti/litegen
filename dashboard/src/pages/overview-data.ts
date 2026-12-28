// The Overview page's figures, kept free of React so they are unit-tested.
import type { ApiKeyInfo, ProxyStats } from '@litegen/sdk';
import { shareText } from '../numbers';
import { budgetOf, type KeyBudget } from './key-quota';

/** Of the requests that ended by themselves, how many completed: one still running, or cancelled, says nothing about it. */
export function successRate({ successful_requests: good, failed_requests: bad }: Pick<ProxyStats, 'successful_requests' | 'failed_requests'>): string {
  return shareText(good, good + bad);
}

/** The models asked for most, and the others together: null when they are all named. */
export function mostUsed({ models_used: used, total_requests, total_cost_usd }: Pick<ProxyStats, 'models_used' | 'total_requests' | 'total_cost_usd'>) {
  const sum = (of: (m: ProxyStats['models_used'][number]) => number, models: ProxyStats['models_used']) => models.reduce((n, m) => n + of(m), 0);
  const rest = (named: ProxyStats['models_used']) => ({ requests: total_requests - sum(m => m.requests, named), cost_usd: Math.max(0, total_cost_usd - sum(m => m.cost_usd, named)) });
  if (used.length <= 9 && rest(used).requests <= 0) return { named: used, others: null };
  const named = used.slice(0, 8);
  return { named, others: rest(named) };
}

const share = ({ spend_usd: spent, max_budget_usd: most }: KeyBudget) => (most > 0 ? spent / most : Infinity);

/** The keys that work and may spend so much, with the budget that stops each first: the one nearest its end, or furthest past it, leads. */
export function budgetsByShare(keys: readonly ApiKeyInfo[]): Array<{ key: ApiKeyInfo; budget: KeyBudget }> {
  return keys.flatMap(key => {
    const budget = key.is_active ? budgetOf(key) : null;
    return budget ? [{ key, budget }] : [];
  }).sort((a, b) => share(b.budget) - share(a.budget) || a.key.name.localeCompare(b.key.name));
}
