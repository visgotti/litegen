import type { KeyIdentity, MeOrg, components } from '@litegen/sdk';

// Who this browser acts as, and what the pages offer them: what the server says
// they may do where they act, in the same words for a person (`GET /v1/auth/me`)
// and an API key (`GET /v1/auth/key`), worked out by the rules its own checks
// use. The pages keep no copy of those rules, and the server still checks every
// call.

export type Role = components['schemas']['Role'];

/** The person or API key the dashboard is signed in as. */
export type Who =
  /** `org`: the organization they act in; null for a person who belongs to none. One that is `suspended` only reads what it has. */
  | { kind: 'person'; org: MeOrg | null }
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

/** Whether they may list the models: everybody who signs in may, and of the API keys one that generates or reads. No permission says it. */
export function listsModels(who: Who | null): boolean {
  return who?.kind !== 'key' || who.scopes.some(scope => scope === 'generate' || scope === 'read');
}

/** The application they act in, whose log and keys the pages show: the one that a person has `chosen`, or a key's own. Null for whoever acts in none. */
export function actsIn(who: Who | null, chosen: string | null): string | null {
  return who?.kind === 'key' ? who.app?.id ?? null : chosen;
}

/** What a page needs of whoever opens it. */
export interface PageNeeds {
  /** `org`: it shows an organization's. `account`: it is a person's, and names the organization itself. */
  needs?: 'org' | 'account';
  /** One of them, where there are several: one's own and anybody's. */
  perm?: string | readonly string[];
  /** It lists the models. */
  models?: true;
  /** Only in this kind of deployment. */
  mode?: 'single_tenant';
}

/** Why a page is not offered: what is missing. Null when it is. */
export function missingFor(page: PageNeeds, who: Who | null, hosted: boolean | null): 'org' | 'account' | 'perm' | 'mode' | null {
  if (page.mode === 'single_tenant' && hosted !== false) return 'mode';
  if (page.needs === 'account' && who?.kind !== 'person') return 'account';
  if (page.needs === 'org' && who?.kind === 'key' && !who.org) return 'org';
  if (page.perm && ![page.perm].flat().some(perm => holds(who, perm))) return 'perm';
  if (page.models && !listsModels(who)) return 'perm';
  return null;
}

/** Where somebody starts, of the pages offered: those without an Overview on what the gateway spends, where they change it, or where they make something. */
export function startOf(offered: readonly string[]): string {
  return ['/', '/spend', '/gateway', '/playground'].find(path => offered.includes(path)) ?? '/models';
}
