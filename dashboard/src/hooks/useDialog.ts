import { useLayoutEffect, useRef, type MouseEvent, type PointerEvent, type SyntheticEvent } from 'react';

/**
 * Every dialog here: the browser's own `<dialog>`, which keeps the keyboard
 * inside, closes on Escape, and gives the focus back to what opened it. An
 * element with `data-autofocus` gets the focus first.
 */
export function useDialog(onClose: () => void, locked = false) {
  const ref = useRef<HTMLDialogElement>(null);
  const pressedOutside = useRef(false);
  // A layout effect: the focus goes back only while the dialog is still in the page.
  useLayoutEffect(() => {
    const el = ref.current!;
    el.showModal();
    el.querySelector<HTMLElement>('[data-autofocus]')?.focus();
    return () => el.close();
  }, []);
  return {
    ref,
    onCancel: (e: SyntheticEvent) => {
      // A file picker inside it raises `cancel` too, and that one bubbles.
      if (e.target !== ref.current) return;
      e.preventDefault();
      if (!locked) onClose();
    },
    // The browser closes a dialog on a second Escape whatever we say.
    onClose: () => { if (locked && ref.current && !ref.current.open) ref.current.showModal(); },
    // Pressed and released outside: a selection dragged out of a field closes nothing.
    onPointerDown: (e: PointerEvent) => { pressedOutside.current = e.target === ref.current; },
    onClick: (e: MouseEvent) => { if (!locked && pressedOutside.current && e.target === ref.current) onClose(); },
  };
}
