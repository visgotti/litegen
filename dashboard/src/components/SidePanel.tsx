import { useId, type ReactNode } from 'react';
import { useDialog } from '../hooks/useDialog';

/** Details of one row, in a panel at the side of the page (`SidePanel` and `Modal` are one dialog in two places). */
export default function SidePanel({ title, testid, closeTestid, actions, onClose, children }: {
  title: ReactNode;
  testid: string;
  closeTestid: string;
  /** Buttons beside Close. */
  actions?: ReactNode;
  onClose: () => void;
  children: ReactNode;
}) {
  const titleId = useId();
  const dialog = useDialog(onClose);
  return (
    <dialog {...dialog} className="modal side-panel" aria-labelledby={titleId}>
      <div className="side-panel-body" data-testid={testid}>
        <div className="side-panel-head">
          <h3 id={titleId} className="side-panel-title">{title}</h3>
          {actions}
          <button type="button" className="btn btn-secondary btn-small" data-testid={closeTestid} data-autofocus onClick={onClose}>Close</button>
        </div>
        {children}
      </div>
    </dialog>
  );
}
