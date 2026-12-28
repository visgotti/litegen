import { useEffect, useRef } from 'react';

/**
 * For the card of what is made. On a phone it stands under the form, below the window: once a run is over, whatever came
 * of it, it comes into view, unless somebody is writing by then. Beside the form it is in view as it is.
 */
export function useResultInView(busy: boolean) {
  const card = useRef<HTMLDivElement>(null);
  const was = useRef(busy);
  useEffect(() => {
    const over = was.current && !busy;
    was.current = busy;
    const [here, form] = [card.current, card.current?.previousElementSibling];
    if (!over || !here || !form || document.activeElement?.matches('input, select, textarea')) return;
    if (here.getBoundingClientRect().top >= form.getBoundingClientRect().bottom) here.scrollIntoView({ block: 'start' });
  }, [busy]);
  return card;
}
