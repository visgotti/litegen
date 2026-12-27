import { useEffect } from 'react';

/** Names the browser's tab after the page: tabs, bookmarks and the history can be told apart. '' for one that has no name. */
export function useTitle(title: string): void {
  useEffect(() => { document.title = title ? `${title} - LiteGen` : 'LiteGen'; }, [title]);
}
