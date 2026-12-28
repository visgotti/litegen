// The API Keys page's list, kept free of React so it is unit-tested.
import type { ApiKeyInfo } from '@litegen/sdk';

/** The badge each status wears. */
export const KEY_TONE: Record<ApiKeyInfo['status'], string> = { active: 'healthy', blocked: 'pending', expired: 'pending', revoked: 'unhealthy' };

/** The keys that have what is typed in their name, their id, the beginning of their secret or their owner's address. The revoked ones are only counted (`hidden`) unless they are asked for too. */
export function keysFound(keys: readonly ApiKeyInfo[], typed: string, revoked: boolean): { shown: ApiKeyInfo[]; hidden: number } {
  const wanted = typed.trim().toLowerCase();
  const found = keys.filter(k => [k.name, k.public_id, k.prefix, k.owner?.email].some(text => text?.toLowerCase().includes(wanted)));
  const shown = revoked ? found : found.filter(k => k.status !== 'revoked');
  return { shown, hidden: found.length - shown.length };
}
