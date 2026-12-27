import type { ReactNode } from 'react';
import { Navigate, useLocation } from 'react-router-dom';
import { useTenant } from '../context/tenant';
import ErrorBanner from './ErrorBanner';

/**
 * Lets a signed-in browser through. Anyone else goes to /login, and comes
 * back here afterwards, unless they left by themselves. Until the server has
 * said which it is, neither: a gateway that doesn't answer has signed nobody
 * out.
 */
export default function RequireAuth({ children }: { children: ReactNode }) {
  const { signIn, unreachableWhy, refresh } = useTenant();
  const location = useLocation();

  if (signIn === 'checking') return <div className="auth-page" data-testid="auth-loading">Loading…</div>;
  if (signIn === 'unreachable') {
    return (
      <div className="auth-page">
        <div className="auth-card">
          <div className="auth-brand"><img className="brand-mark" src="/litegen-logo.png" alt="" /> LiteGen</div>
          <ErrorBanner error={unreachableWhy} testid="auth-unreachable" onRetry={() => void refresh()} />
        </div>
      </div>
    );
  }
  if (signIn === 'left') return <Navigate to="/login" replace />;
  if (signIn === 'out') {
    return <Navigate to={`/login?next=${encodeURIComponent(location.pathname + location.search)}`} replace />;
  }
  return <>{children}</>;
}
