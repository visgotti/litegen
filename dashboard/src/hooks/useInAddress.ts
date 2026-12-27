import { useCallback, useEffect, useState } from 'react';
import { useSearchParams } from 'react-router-dom';

export interface InAddress {
  /** What the address says of `name`, '' when it says nothing. */
  get: (name: string) => string;
  /** Change it in place. '' takes a name out. */
  put: (patch: Record<string, string>) => void;
  /** Change it as a step that Back undoes: something opened, or closed. */
  go: (patch: Record<string, string>) => void;
}

/** What a page shows, kept in its address: a reload, a link and the way back to it show the same. */
export function useInAddress(): InAddress {
  const [params, setParams] = useSearchParams();
  const change = useCallback((patch: Record<string, string>, replace: boolean) => setParams(now => {
    const next = new URLSearchParams(now);
    for (const [name, value] of Object.entries(patch)) {
      if (value) next.set(name, value);
      else next.delete(name);
    }
    return next;
  }, { replace }), [setParams]);
  return {
    get: name => params.get(name) ?? '',
    put: useCallback(patch => change(patch, true), [change]),
    go: useCallback(patch => change(patch, false), [change]),
  };
}

/** How long nothing has changed before the address follows. A browser whose address is changed at every key gives up on it. */
const SETTLED_MS = 300;

/**
 * What a list that is all here is narrowed by: it holds as soon as it is typed
 * or chosen, and is in the address a moment later. (A list the server narrows
 * waits to be told: `useListFilters`.)
 */
export function useNarrowed<K extends string>(names: readonly K[]): [held: Record<K, string>, narrow: (patch: Partial<Record<K, string>>) => void] {
  const { get, put } = useInAddress();
  const said = Object.fromEntries(names.map(name => [name, get(name)])) as Record<K, string>;
  const [held, setHeld] = useState(said);
  // The address changed by itself (Back, a link): the list follows.
  const address = JSON.stringify(said);
  const [seen, setSeen] = useState(address);
  if (address !== seen) {
    setSeen(address);
    setHeld(said);
  }
  const wanted = JSON.stringify(held);
  useEffect(() => {
    if (wanted === address) return;
    const timer = setTimeout(() => put(JSON.parse(wanted) as Record<K, string>), SETTLED_MS);
    return () => clearTimeout(timer);
  }, [wanted, address, put]);
  return [held, patch => setHeld(now => ({ ...now, ...patch }))];
}
