import { useState } from 'react';
import { useLocation, useNavigationType, useSearchParams } from 'react-router-dom';

export interface ListFilters<K extends string> {
  /** What the list shows now: the filters in the address, '' for one not set. */
  applied: Record<K, string>;
  /** Which of them are other than usual. */
  changed: readonly K[];
  page: number;
  /** What is typed and not applied yet. */
  draft: Record<K, string>;
  set: (patch: Partial<Record<K, string>>) => void;
  /** Show the list as it is typed, `now` with it. */
  apply: (now?: Partial<Record<K, string>>) => void;
  clear: () => void;
  goTo: (page: number) => void;
}

/** What stands with an address that the form went to itself. */
const OWN = 'filters';

/**
 * A list's filters and page, kept in the address: a reload, a link and the Back button show the same list. `defaults`
 * hold where the address says nothing; one that was emptied is in it, blank. What else stands there, the tab of the page
 * say, stays.
 */
export function useListFilters<K extends string>(names: readonly K[], defaults: Partial<Record<K, string>> = {}): ListFilters<K> {
  const [params, setParams] = useSearchParams();
  const [{ state }, by] = [useLocation(), useNavigationType()];
  const usual = Object.fromEntries(names.map(n => [n, defaults[n] ?? ''])) as Record<K, string>;
  const read = () => Object.fromEntries(names.map(n => [n, params.get(n) ?? usual[n]])) as Record<K, string>;
  const applied = read();
  const [draft, setDraft] = useState(applied);
  // The address changed by itself (Back, a link): the form follows. One it went to itself comes a moment later than the
  // press, and what was typed since stays.
  const address = JSON.stringify(applied);
  const [seen, setSeen] = useState(address);
  if (address !== seen) {
    setSeen(address);
    if (state !== OWN || by === 'POP') setDraft(applied);
  }

  const go = (filters: Record<K, string>, page: number) => setParams(now => {
    const next = new URLSearchParams(now);
    for (const n of names) {
      if (filters[n] === usual[n]) next.delete(n);
      else next.set(n, filters[n]);
    }
    if (page > 1) next.set('page', String(page));
    else next.delete('page');
    return next;
  }, { state: OWN });
  const show = (filters: Record<K, string>) => {
    const typed = Object.fromEntries(names.map(n => [n, filters[n].trim()])) as Record<K, string>;
    setDraft(typed);
    go(typed, 1);
  };
  return {
    applied,
    changed: names.filter(n => applied[n] !== usual[n]),
    page: Math.max(1, Number.parseInt(params.get('page') ?? '', 10) || 1),
    draft,
    set: patch => setDraft(d => ({ ...d, ...patch })),
    apply: (now = {}) => show({ ...draft, ...now }),
    clear: () => show(usual),
    goTo: page => go(applied, page),
  };
}
