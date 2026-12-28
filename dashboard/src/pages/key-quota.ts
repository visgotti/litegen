// What a key may spend, as every list of keys says it, kept free of React so it is unit-tested.
import type { ApiKeyInfo, EntityLimits } from '@litegen/sdk';
import { formatTotal } from '../money';

/** What a key is held to by itself, whatever budget it has beside it: its quota and its rate. '' for one that has neither. */
export function ownLimits(key: Pick<ApiKeyInfo, 'token_quota' | 'tokens_used' | 'rpm_limit'>): string {
  return [
    key.token_quota != null && `${formatTotal(key.tokens_used)} of its lifetime quota of ${formatTotal(key.token_quota)} spent`,
    key.rpm_limit != null && `${key.rpm_limit.toLocaleString()} request${key.rpm_limit === 1 ? '' : 's'} a minute`,
  ].filter(Boolean).join(', ');
}

/** A budget of a key's: how much of it is spent, and when it starts again, if it does. */
export type KeyBudget = Pick<EntityLimits, 'spend_usd' | 'soft_budget_usd' | 'budget_reset_at'> & { max_budget_usd: number };

/** `$12.50 / $20.00`. */
export const spentText = ({ spend_usd, max_budget_usd }: Pick<KeyBudget, 'spend_usd' | 'max_budget_usd'>) => `${formatTotal(spend_usd)} / ${formatTotal(max_budget_usd)}`;

/** A key's quota, for all its life, in dollars: `token_quota` is what it may spend and `tokens_used` what it has (the wire names predate that). Null for a key without. */
export const quotaOf = ({ token_quota, tokens_used }: Pick<ApiKeyInfo, 'token_quota' | 'tokens_used'>): KeyBudget | null => (
  token_quota == null ? null : { spend_usd: tokens_used, max_budget_usd: token_quota });

/**
 * The budget that stops a key first: its quota, or the one of its limits,
 * which may start again, whichever has less left. Null for a key that may
 * spend without end.
 */
export function budgetOf({ limits, ...key }: Pick<ApiKeyInfo, 'token_quota' | 'tokens_used' | 'limits'>): KeyBudget | null {
  const quota = quotaOf(key);
  const window = limits?.max_budget_usd == null ? null : { ...limits, max_budget_usd: limits.max_budget_usd };
  if (!quota || !window) return quota ?? window;
  const left = (b: KeyBudget) => b.max_budget_usd - b.spend_usd;
  return left(quota) <= left(window) ? quota : window;
}
