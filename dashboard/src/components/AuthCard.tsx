import type { ReactNode } from 'react';
import { useTenant } from '../context/tenant';
import { useTitle } from '../hooks/useTitle';

/**
 * The card of the pages outside the dashboard: signing in and up, an
 * invitation, a password reset, an app's request. What such a page offers is
 * the gateway's to say, so it is drawn once that was asked: nothing on it goes
 * away again.
 */
export default function AuthCard({ title, testid, wide, children }: { title: ReactNode; testid?: string; wide?: boolean; children: ReactNode }) {
  const { configAsked } = useTenant();
  useTitle(typeof title === 'string' ? title : '');
  return (
    <div className="auth-page" data-testid="auth-page">
      <div className={wide ? 'auth-card auth-card-wide' : 'auth-card'} data-testid={testid}>
        <div className="auth-brand"><img className="brand-mark" src="/litegen-logo.png" alt="" /> LiteGen</div>
        {configAsked ? <><h2 className="auth-title">{title}</h2>{children}</> : <p className="auth-wait">Loading…</p>}
      </div>
    </div>
  );
}
