import type { KeyIdentity, MeOrg, components } from '@litegen/sdk';

// Who this browser acts as, and what the pages offer them: what the server says
// they may do where they act, in the same words for a person (`GET /v1/auth/me`)
// and an API key (`GET /v1/auth/key`), worked out by the rules its own checks
// use. The pages keep no copy of those rules, and the server still checks every
// call.

export type Role = components['schemas']['Role'];

/** An organization of a person's. `suspended`: the gateway's operator stopped it, so that it only reads what it has. */
export type OwnOrg = MeOrg & { suspended?: { at: string; reason?: string | null } | null };

/** The person or API key the dashboard is signed in as. */
export type Who =
  /** `org`: the organization they act in; null for a person who belongs to none. */
  | { kind: 'person'; org: OwnOrg | null }
  | ({ kind: 'key' } & KeyIdentity);

/** Whether to offer what takes `perm`. */
export function holds(who: Who | null, perm: string): boolean {
  const held = who?.kind === 'person' ? who.org?.permissions : who?.permissions;
  return held?.includes(perm) ?? false;
}

/** The roles they may give, and whose holders they may act on. */
export function outranks(who: Who | null): readonly string[] {
  if (who?.kind === 'person') return who.org?.outranks ?? [];
  return who?.operator ? ['admin', 'member', 'viewer'] : [];
}

/**
 * Whether to offer a person their own account. In no organization, they keep it on a hosted gateway only: a
 * single-tenant one refuses whoever was removed from its organization everything but joining it again.
 */
export function keepsAccount(who: Who | null, hosted: boolean | null): boolean {
  return who?.kind === 'person' && (who.org !== null || hosted !== false);
}

/** What a page needs of whoever opens it. */
export interface PageNeeds {
  /** `org`: it shows an organization's. `account`: it is a person's, and names the organization itself. */
  needs?: 'org' | 'account';
  /** One of them, where there are several: one's own and anybody's. */
  perm?: string | readonly string[];
  /** Only in this kind of deployment. */
  mode?: 'single_tenant';
}

/** Why a page is not offered: what is missing. Null when it is. */
export function missingFor(page: PageNeeds, who: Who | null, hosted: boolean | null): 'org' | 'account' | 'perm' | 'mode' | null {
  if (page.mode === 'single_tenant' && hosted !== false) return 'mode';
  if (page.needs === 'account' && who?.kind !== 'person') return 'account';
  if (page.needs === 'org' && who?.kind === 'key' && !who.org) return 'org';
  if (page.perm && ![page.perm].flat().some(perm => holds(who, perm))) return 'perm';
  return null;
}

/** Where somebody starts, of the pages offered: those without an Overview on what the gateway spends, where they change it, or where they make something. */
export function startOf(offered: readonly string[]): string {
  return ['/', '/spend', '/gateway', '/playground'].find(path => offered.includes(path)) ?? '/models';
}
