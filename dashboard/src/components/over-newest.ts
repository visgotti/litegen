// A form somebody else may have saved meanwhile, in another tab or at another
// desk. The server takes a form whole, so one sent as this page once read it
// would put back what they changed: a budget they took away, or files they made
// private. So nothing is sent that this page didn't show: theirs is shown first,
// with what was changed here over it, and whoever changed it presses Save again.
// Kept free of React so it is unit-tested.
import type { ModelPool } from './model-pool';

/** Why nothing was saved. */
export const SAVED_MEANWHILE = 'Somebody else saved this meanwhile, so nothing was saved yet. What they changed is shown now, but for what you changed too: there yours takes the place of theirs when you save again.';

const isFields = (v: unknown): v is Record<string, unknown> => typeof v === 'object' && v !== null && !Array.isArray(v);
const inOrder = (_: string, v: unknown) => (isFields(v) ? Object.fromEntries(Object.entries(v).sort(([a], [b]) => (a < b ? -1 : 1))) : v);

/** Whether they say the same, in whatever order their fields come. */
export const same = (a: unknown, b: unknown) => JSON.stringify(a, inOrder) === JSON.stringify(b, inOrder);

/** `list`, with what was added to `was` and taken from it to make `is`. */
const ticks = <T,>(list: readonly T[], was: readonly T[], is: readonly T[]): T[] =>
  [...list.filter(one => is.includes(one) || !was.includes(one)), ...is.filter(one => !was.includes(one) && !list.includes(one))];

function merged(now: unknown, was: unknown, is: unknown): unknown {
  if (same(was, is)) return now;
  if (Array.isArray(now) && Array.isArray(was) && Array.isArray(is)) return ticks(now, was, is);
  if (isFields(now) && isFields(was) && isFields(is)) return Object.fromEntries(Object.keys(is).map(field => [field, merged(now[field], was[field], is[field])]));
  return is;
}

/** The form of what is stored `now`, with what was `typed` into this one since it was `filled`: of a list, each one's ticks. */
export function overNewest<F extends object>(now: F, filled: F, typed: F): F {
  return merged(now, filled, typed) as F;
}

/** The same for the models that may be used: nothing where one of the three is every model, and there are no ticks to tell apart. */
export function poolOverNewest(now: ModelPool, read: ModelPool, picked: ModelPool): ModelPool | undefined {
  if ([now, read, picked].some(pool => pool.mode === 'all')) return undefined;
  return { mode: 'select', models: ticks(now.models, read.models, picked.models) };
}
