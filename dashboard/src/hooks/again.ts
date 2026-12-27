/** What of a document this needs: whether anybody sees the page. */
type Page = EventTarget & { readonly hidden: boolean };

/**
 * Read again `wait` milliseconds from now, but not while the page is hidden: then as soon as somebody looks at it, so
 * that a tab left open in the background asks nothing. Returns how to call it off.
 */
export function afterWaiting(wait: number, read: () => void, page: Page = document): () => void {
  let due = false;
  const readIfSeen = () => {
    if (!due || page.hidden) return;
    due = false;
    read();
  };
  const timer = setTimeout(() => { due = true; readIfSeen(); }, wait);
  page.addEventListener('visibilitychange', readIfSeen);
  return () => {
    clearTimeout(timer);
    page.removeEventListener('visibilitychange', readIfSeen);
  };
}
