import { useEffect, useRef, useState } from 'react';
import { subscribe, type Toast } from './toast-store';

/**
 * What went through, said for a few seconds in the corner. It is a popover so
 * that it shows above a dialog too, and it is always there, since a screen
 * reader announces only what is added to something it already knows.
 */
export default function ToastContainer() {
  const [toasts, setToasts] = useState<Toast[]>([]);
  const box = useRef<HTMLDivElement>(null);

  useEffect(() => {
    box.current?.showPopover();
    return subscribe(t => {
      setToasts(shown => [...shown, t]);
      window.setTimeout(() => setToasts(shown => shown.filter(x => x.id !== t.id)), t.ttlMs);
      // Whatever opened last is on top: come back up over an open dialog.
      if (document.querySelector('dialog[open]')) {
        box.current?.hidePopover();
        box.current?.showPopover();
      }
    });
  }, []);

  return (
    <div ref={box} popover="manual" className="toast-container" role="status">
      {toasts.map(t => <div key={t.id} className={`toast ${t.level}`} data-testid={`toast-${t.level}`}>{t.message}</div>)}
    </div>
  );
}
