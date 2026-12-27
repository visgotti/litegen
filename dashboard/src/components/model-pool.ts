// Which models an organization, or one of its applications, may use: every one
// (`all`), or those listed (`select`), none included. Kept free of React so it
// is unit-tested.
import type { OrgAllowedModels } from '@litegen/sdk';

export type ModelPool = OrgAllowedModels;

export function allows(pool: ModelPool, id: string): boolean {
  return pool.mode === 'all' || pool.models.includes(id);
}

/** What a pool lets through, in a sentence: "Yours allows …". */
export function named(pool: ModelPool): string {
  if (pool.mode === 'all') return 'every model';
  if (pool.models.length === 1) return pool.models[0];
  return `${pool.models.length || 'no'} models`;
}

/** Whether two pools let the same models through. */
export function samePool(a: ModelPool, b: ModelPool): boolean {
  if (a.mode !== b.mode) return false;
  if (a.mode === 'all') return true;
  const listed = new Set(a.models);
  return listed.size === new Set(b.models).size && b.models.every(m => listed.has(m));
}

/**
 * `pool` opened to every model, or restricted to a list: the one it had
 * before it was opened here, else every model, so that restricting takes
 * nothing away by itself.
 */
export function withMode(pool: ModelPool, mode: ModelPool['mode'], every: readonly string[]): ModelPool {
  if (mode === pool.mode) return pool;
  return { mode, models: mode === 'select' && pool.models.length === 0 ? [...every] : pool.models };
}

/** `pool` with `ids` ticked, or unticked. */
export function ticked(pool: ModelPool, ids: readonly string[], on: boolean): ModelPool {
  const others = pool.models.filter(m => !ids.includes(m));
  return { ...pool, models: on ? [...others, ...ids] : others };
}
