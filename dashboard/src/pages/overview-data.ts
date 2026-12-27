// The Overview page's figures, kept free of React so they are unit-tested.
import type { ApiKeyInfo, ProxyStats } from '@litegen/sdk';
import { shareText } from '../numbers';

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

const quotaShare = (k: ApiKeyInfo) => (k.token_quota! > 0 ? k.tokens_used / k.token_quota! : Infinity);

/** The keys that work and have a quota, the one nearest its end, or furthest past it, first. */
export function quotasByShare(keys: readonly ApiKeyInfo[]): ApiKeyInfo[] {
  return keys.filter(k => k.is_active && k.token_quota != null).sort((a, b) => quotaShare(b) - quotaShare(a) || a.name.localeCompare(b.name));
}
