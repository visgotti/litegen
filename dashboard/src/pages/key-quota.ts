// A key's quota on the Keys page, kept free of React so it is unit-tested.
import type { ApiKeyInfo } from '@litegen/sdk';
import { formatTotal } from '../money';

/** What the key has spent of its quota, in dollars: `token_quota` is a USD
 *  budget cap and `tokens_used` the USD spent (the wire names predate that);
 *  a dash for a key with no cap. */
export function quotaText(key: Pick<ApiKeyInfo, 'token_quota' | 'tokens_used'>): string {
  if (key.token_quota == null) return '—';
  return `${formatTotal(key.tokens_used)} / ${formatTotal(key.token_quota)}`;
}

/** What a key is held to by itself, whatever budget it has beside it: its quota and its rate. '' for one that has neither. */
export function ownLimits(key: Pick<ApiKeyInfo, 'token_quota' | 'tokens_used' | 'rpm_limit'>): string {
  return [
    key.token_quota != null && `${formatTotal(key.tokens_used)} of its ${formatTotal(key.token_quota)} quota spent`,
    key.rpm_limit != null && `${key.rpm_limit.toLocaleString()} request${key.rpm_limit === 1 ? '' : 's'} a minute`,
  ].filter(Boolean).join(', ');
}
