// What a vendor says of a stored key, and how the pages word it, kept free of
// React so it is unit-tested.
import type { ProviderConfigView, components } from '@litegen/sdk';
import { TESTS } from './model-list';

/** `no_credit`: the vendor takes the key, and its account can't pay. A server from before leaves it out. */
export type VendorCheck = components['schemas']['VendorKeyCheck'] & { no_credit?: boolean };

export interface Standing {
  text: string;
  /** A badge's colour; '' for what is neither good nor bad. */
  tone: 'healthy' | 'unhealthy' | 'pending' | '';
}

const SAID: Record<VendorCheck['verdict'], Standing> = {
  accepted: { text: 'key accepted', tone: 'healthy' },
  refused: { text: 'key refused', tone: 'unhealthy' },
  // A vendor that couldn't be asked says nothing of the key.
  unknown: { text: 'not checked', tone: 'pending' },
};

/**
 * How the gateway stands with a vendor, from its config and what the vendor
 * said last, if it was asked. Red is for what fails: one that nobody set up, or
 * that somebody switched off, does as it was told.
 */
export function standingOf({ name, active, enabled, has_secret }: ProviderConfigView, check?: VendorCheck): Standing {
  if (name === TESTS) return active ? { text: 'on', tone: 'healthy' } : { text: 'off', tone: '' };
  if (!enabled) return { text: 'switched off', tone: '' };
  if (!active) return has_secret ? { text: 'not working', tone: 'unhealthy' } : { text: 'no key', tone: '' };
  if (check?.no_credit) return { text: 'no credit', tone: 'unhealthy' };
  return check ? SAID[check.verdict] : { text: 'active', tone: 'healthy' };
}
