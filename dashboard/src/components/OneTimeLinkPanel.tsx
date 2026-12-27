import type { ReactNode } from 'react';
import CopyButton from './CopyButton';

/**
 * A link the server shows only once (an invitation's, a password reset's),
 * with a Copy button and Done. litegen sends no email, so the person on this
 * page hands the link over. Test ids: `${tid}-link`, `${tid}-link-copy`,
 * `${tid}-close`.
 */
export default function OneTimeLinkPanel({ tid, heading, note, link, onClose }: {
  tid: string;
  heading: string;
  note: ReactNode;
  link: string;
  onClose: () => void;
}) {
  return (
    <>
      <div className="alert alert-success">
        <strong>{heading}</strong>
        <p className="mg-muted mg-small">{note}</p>
        <div className="one-time-link">
          <input className="input" readOnly aria-label="Link" data-autofocus data-testid={`${tid}-link`} value={link} onFocus={e => e.target.select()} />
          <CopyButton text={link} what="the link" testid={`${tid}-link-copy`} />
        </div>
      </div>
      <button type="button" className="btn btn-secondary" data-testid={`${tid}-close`} onClick={onClose}>Done</button>
    </>
  );
}
