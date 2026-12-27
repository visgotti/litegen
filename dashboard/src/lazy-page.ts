import { lazy, type ComponentType } from 'react';

const LOADED_ANEW_AT = 'litegen_loaded_anew_at';
/** Failing again this soon after that, the file is missing for another reason than an old tab. */
const SOON_MS = 30_000;

/**
 * Whether to load the dashboard anew for a file that didn't come. A deploy puts
 * new files in the place of the ones an open tab knows, and that brings the
 * tab up to date. Never twice in a row, since that would go on for ever.
 */
export function mayLoadAnew(kept: Pick<Storage, 'getItem' | 'setItem'>, now: number): boolean {
  if (now - Number(kept.getItem(LOADED_ANEW_AT) ?? 0) < SOON_MS) return false;
  kept.setItem(LOADED_ANEW_AT, String(now));
  return true;
}

/** A page whose code is fetched when somebody first opens it. */
export function lazyPage(load: () => Promise<{ default: ComponentType }>) {
  return lazy(() => load().catch((error: unknown) => {
    if (!mayLoadAnew(sessionStorage, Date.now())) throw error;
    // The address is already that of the page asked for.
    window.location.reload();
    return new Promise<never>(() => {});
  }));
}
