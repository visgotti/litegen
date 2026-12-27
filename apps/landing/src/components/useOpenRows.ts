'use client';

import { useEffect, useState } from 'react';

/** The id an address names after its `#`. */
function named(): string {
  try {
    return decodeURIComponent(window.location.hash.slice(1));
  } catch {
    return ''; // a stray % in it
  }
}

/**
 * Which rows of a list stand open, in step with the address: `…#<id>` opens that
 * row and brings it into view, and opening a row puts it into the address, which
 * can then be sent to somebody. `reveal` shows every row, since a search may be
 * hiding the one an address asks for.
 */
export function useOpenRows(ids: ReadonlySet<string>, reveal: () => void) {
  const [open, setOpen] = useState<ReadonlySet<string>>(new Set());
  const [asked, setAsked] = useState('');

  useEffect(() => {
    const follow = () => {
      const id = named();
      if (!ids.has(id)) return;
      reveal();
      setOpen((rows) => new Set(rows).add(id));
      setAsked(id);
    };
    follow();
    window.addEventListener('hashchange', follow);
    return () => window.removeEventListener('hashchange', follow);
    // One listener for as long as the list stands: neither argument changes what it does.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Once its details are there, and the rows a search had hidden above it.
  useEffect(() => {
    if (!asked) return;
    document.getElementById(asked)?.scrollIntoView({ block: 'start', behavior: 'instant' });
    setAsked('');
  }, [asked]);

  const toggle = (id: string) => {
    const opens = !open.has(id);
    setOpen((rows) => {
      const next = new Set(rows);
      if (opens) next.add(id);
      else next.delete(id);
      return next;
    });
    // In place of the entry there is: Back leaves the page, not the last row looked at.
    if (opens || named() === id) window.history.replaceState(null, '', opens ? `#${id}` : window.location.pathname + window.location.search);
  };

  return { open, toggle };
}
