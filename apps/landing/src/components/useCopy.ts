'use client';

import { useCallback, useState } from 'react';

/** Copies a text, and says for a moment that it has. */
export function useCopy(): [copied: boolean, copy: (text: string) => Promise<void>] {
  const [copied, setCopied] = useState(false);
  const copy = useCallback(async (text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1600);
    } catch {
      // No clipboard, as on a page that came over plain HTTP: nothing is said.
    }
  }, []);
  return [copied, copy];
}
