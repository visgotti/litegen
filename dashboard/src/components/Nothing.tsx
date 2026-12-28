import type { ReactNode } from 'react';
import type { ListFilters } from '../hooks/useListFilters';

/** What a list says that holds nothing: that there is nothing yet, and what to do about it (`children`); or that nothing is what it was narrowed to, and the way back. */
export default function Nothing<K extends string>({ of, list, children }: {
  /** "requests". */
  of: string;
  /** What the list is narrowed by, where it is. */
  list?: ListFilters<K>;
  children?: ReactNode;
}) {
  if (list && list.changed.length > 0) return <>No {of} match these filters. <button type="button" className="link-button" onClick={list.clear}>Clear the filters</button></>;
  return list && list.page > 1 ? <>No {of} on this page.</> : <>No {of} yet. {children}</>;
}
