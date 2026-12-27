import { useState } from 'react';
import { useSearchParams } from 'react-router-dom';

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

/**
 * A list's filters and page, kept in the address: a reload, a link and the Back button show the same list. `defaults`
 * hold where the address says nothing; one that was emptied is in it, blank.
 */
export function useListFilters<K extends string>(names: readonly K[], defaults: Partial<Record<K, string>> = {}): ListFilters<K> {
  const [params, setParams] = useSearchParams();
  const usual = Object.fromEntries(names.map(n => [n, defaults[n] ?? ''])) as Record<K, string>;
  const read = () => Object.fromEntries(names.map(n => [n, params.get(n) ?? usual[n]])) as Record<K, string>;
  const applied = read();
  const [draft, setDraft] = useState(applied);
  // The address changed by itself (Back, a link): the form follows.
  const address = JSON.stringify(applied);
  const [seen, setSeen] = useState(address);
  if (address !== seen) {
    setSeen(address);
    setDraft(applied);
  }

  const go = (filters: Record<K, string>, page: number) => {
    const next = Object.fromEntries(names.map(n => [n, filters[n].trim()] as const).filter(([n, v]) => v !== usual[n]));
    setParams(page > 1 ? { ...next, page: String(page) } : next);
  };
  return {
    applied,
    changed: names.filter(n => applied[n] !== usual[n]),
    page: Math.max(1, Number.parseInt(params.get('page') ?? '', 10) || 1),
    draft,
    set: patch => setDraft(d => ({ ...d, ...patch })),
    apply: (now = {}) => go({ ...draft, ...now }, 1),
    clear: () => { setDraft(usual); go(usual, 1); },
    goTo: page => go(applied, page),
  };
}
