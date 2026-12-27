// What the Health page says of a vendor, kept free of React so it is unit-tested.
import type { HealthResponse, ProviderHealth } from '@litegen/sdk';
import { waitText } from '../errors';

// The report as the server writes it. What came after the SDK's own type is
// optional: an older server leaves it out.

/** Why, and for how long yet, requests go out on the provider's other keys. */
interface LeftAlone { why: string; for_seconds: number }

interface KeyReport { name: string; key: ProviderHealth['key']; no_credit: boolean; message: string; left_alone: LeftAlone | null }

/** Requests of the last minutes, and how many of them failed for whatever reason. */
interface Lately { minutes: number; requests: number; failed: number }

export type VendorReport = ProviderHealth & { no_credit?: boolean; keys?: KeyReport[]; recent?: Lately | null };

/** What kept failing and is sent nothing for now; every model of the gateway's own key where `model` is null. */
interface OpenCircuit { provider: string; model: string | null; for_seconds: number }

export type HealthReport = Omit<HealthResponse, 'providers'> & {
  providers: VendorReport[];
  circuits?: OpenCircuit[];
  version?: { version: string; commit: string };
};

/** How a vendor's row reads: one that takes the key can make nothing for an account without credit, and one that couldn't be asked says nothing of the key. */
export function badgeOf({ key, no_credit }: Pick<VendorReport, 'key' | 'no_credit'>): { tone: string; text: string } {
  if (key === 'refused') return { tone: 'unhealthy', text: 'key refused' };
  if (no_credit) return { tone: 'unhealthy', text: 'no credit' };
  return key === 'accepted' ? { tone: 'healthy', text: 'healthy' } : { tone: 'pending', text: 'not checked' };
}

/** What came of the last minutes' requests; a dash when nobody could say. */
export function latelyText(recent: Lately | null | undefined): string {
  if (!recent) return '—';
  const { requests, failed } = recent;
  if (requests === 0) return 'no requests';
  return failed > 0 ? `${failed.toLocaleString()} of ${requests.toLocaleString()} failed` : `${requests.toLocaleString()} request${requests === 1 ? '' : 's'}`;
}

const WHY: Record<string, string> = {
  refused: 'the vendor refuses it',
  no_credit: 'its account has no credit',
  busy: 'the vendor is busy',
  not_allowed: 'it may not do what it was asked to',
};

/** Why a key serves nothing for now while another will do. */
export function leftAloneText({ why, for_seconds }: LeftAlone): string {
  return `left alone for ${waitText(for_seconds * 1000)}: ${WHY[why] ?? why}`;
}
