import { useEffect, useRef } from 'react';
import { useLocation, useNavigationType } from 'react-router-dom';

/**
 * For the element a page is drawn in: another page starts at its top, and the
 * keyboard with it, instead of somewhere down the window and behind the whole
 * menu. A page that takes the focus itself keeps it.
 */
export function usePageStart<T extends HTMLElement>() {
  const ref = useRef<T>(null);
  const { pathname } = useLocation();
  const how = useNavigationType();
  const shown = useRef(pathname);
  useEffect(() => {
    if (shown.current === pathname) return;
    shown.current = pathname;
    // The way back is the browser's: it knows where one was.
    if (how !== 'POP') window.scrollTo(0, 0);
    const at = document.activeElement;
    if (!at || at === document.body || at.closest('nav')) ref.current?.focus({ preventScroll: true });
  }, [pathname, how]);
  return ref;
}
