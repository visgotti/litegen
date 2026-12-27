import { useId, type ReactNode } from 'react';
import { useDialog } from '../hooks/useDialog';

interface Props {
  title: ReactNode;
  testid: string;
  /** Escape, or a press outside. */
  onClose: () => void;
  /** Only its own button closes it: what it shows can't be shown again. */
  locked?: boolean;
  /** It asks something that must be answered (`alertdialog`); `describedBy` names the question. */
  alert?: boolean;
  describedBy?: string;
  width?: number;
  children: ReactNode;
}

/** A dialog in the middle of the page. */
export default function Modal({ title, testid, onClose, locked, alert, describedBy, width = 440, children }: Props) {
  const titleId = useId();
  const dialog = useDialog(onClose, locked);
  return (
    <dialog {...dialog} className="modal" role={alert ? 'alertdialog' : undefined} aria-labelledby={titleId}
      aria-describedby={describedBy} style={{ width }}>
      <div className="modal-body" data-testid={testid}>
        <h3 id={titleId} className="modal-title">{title}</h3>
        {children}
      </div>
    </dialog>
  );
}
