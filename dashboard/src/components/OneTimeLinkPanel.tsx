import type { ReactNode } from 'react';
import { linkToGive, opensHereOnly } from '../api-address';
import CopyButton from './CopyButton';

/**
 * A link the server shows only once (an invitation's, a password reset's),
 * with a Copy button and Done. litegen sends no email, so the person on this
 * page hands the link over. Test ids: `${tid}-link`, `${tid}-link-copy`,
 * `${tid}-only-here`, `${tid}-close`.
 */
export default function OneTimeLinkPanel({ tid, heading, note, page, token, made, onClose }: {
  tid: string;
  heading: string;
  note: ReactNode;
  /** The page of this dashboard that takes the token (App.tsx). */
  page: 'invite' | 'reset-password';
  token: string;
  /** The same link as the server made it. */
  made?: string | null;
  onClose: () => void;
}) {
  const link = linkToGive(`/${page}/${encodeURIComponent(token)}`, made, window.location);
  return (
    <>
      <div className="notice notice-good">
        <strong>{heading}</strong>
        <p>{note}</p>
        <div className="with-button">
          <input className="input" readOnly aria-label="Link" data-autofocus data-testid={`${tid}-link`} value={link} onFocus={e => e.target.select()} />
          <CopyButton text={link} what="the link" testid={`${tid}-link-copy`} />
        </div>
      </div>
      {opensHereOnly(link) && (
        <p className="note-warn" data-testid={`${tid}-only-here`}>
          It opens on this computer only. For links that others can open, start LiteGen with <code>LITEGEN__SERVER__PUBLIC_BASE_URL</code>, the address they reach it at.
        </p>
      )}
      <button type="button" className="btn" data-testid={`${tid}-close`} onClick={onClose}>Done</button>
    </>
  );
}
