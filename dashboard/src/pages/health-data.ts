// What the Health page says of a vendor, kept free of React so it is unit-tested.
import type { ProviderHealth, VendorKeyCheck, components } from '@litegen/sdk';
import { waitText } from '../errors';

/** Why, and for how long yet, requests go out on the provider's other keys. */
type LeftAlone = components['schemas']['KeyLeftAlone'];

/** Whose keys an entry is about: the gateway's own, or on a gateway of one organization those that it saved under Providers, which have an entry beside them. */
const whoseOf = (p: ProviderHealth) => p.whose ?? 'gateway';

/** What tells an entry from every other. */
export const rowIdOf = (p: ProviderHealth): string => `${p.provider}:${p.modality}:${whoseOf(p)}`;

/** What each vendor said of the gateway's own key there, by the vendor's name. */
export function gatewaysChecks(providers: readonly ProviderHealth[]): Map<string, VendorKeyCheck> {
  return new Map(providers.filter(p => whoseOf(p) === 'gateway').map(p => [p.provider, { verdict: p.key, no_credit: p.no_credit, message: p.message ?? '' }]));
}

/** How a vendor's row reads: one that takes the key can make nothing for an account without credit, and one that couldn't be asked says nothing of the key. */
export function badgeOf({ key, no_credit }: Pick<ProviderHealth, 'key' | 'no_credit'>): { tone: string; text: string } {
  if (key === 'refused') return { tone: 'unhealthy', text: 'key refused' };
  if (no_credit) return { tone: 'unhealthy', text: 'no credit' };
  return key === 'accepted' ? { tone: 'healthy', text: 'healthy' } : { tone: 'pending', text: 'not checked' };
}

/** What came of the last minutes' requests; a dash when nobody could say. */
export function latelyText(recent: ProviderHealth['recent']): string {
  if (!recent) return '—';
  const { requests, failed } = recent;
  if (requests === 0) return 'no requests';
  return failed > 0 ? `${failed.toLocaleString()} of ${requests.toLocaleString()} failed` : `${requests.toLocaleString()} request${requests === 1 ? '' : 's'}`;
}

const WHY: Record<string, string> = {
  refused: 'the provider refuses it',
  no_credit: 'its account has no credit',
  busy: 'the provider is busy',
  not_allowed: 'it may not do what it was asked to',
};

/** Why a key serves nothing for now while another will do. */
export function leftAloneText({ why, for_seconds }: LeftAlone): string {
  return `left alone for ${waitText(for_seconds * 1000)}: ${WHY[why] ?? why}`;
}
