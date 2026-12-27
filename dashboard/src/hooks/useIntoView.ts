import { useEffect, useRef } from 'react';

/**
 * For what a press brought about, which may show far from the button: put on
 * an element, it brings that into view when `about` says something new. What
 * is in view already moves nothing.
 */
export function useIntoView<T extends HTMLElement>(about: string) {
  const ref = useRef<T>(null);
  useEffect(() => {
    if (about) ref.current?.scrollIntoView({ block: 'nearest' });
  }, [about]);
  return ref;
}
