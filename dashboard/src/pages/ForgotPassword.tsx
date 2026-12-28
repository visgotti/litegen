import { Link } from 'react-router-dom';
import AuthCard from '../components/AuthCard';
import { useTenant } from '../context/tenant';

/**
 * Where "Forgot password?" leads. LiteGen sends no email, so there is no form
 * to fill in here: an admin of the person's organization makes a reset link
 * and hands it over, and the link opens this dashboard's reset page. An Owner
 * has nobody above them: only the gateway's master key makes one for them. On a
 * gateway of one organization they are likely to have it, on a hosted one never.
 */
export default function ForgotPassword() {
  const { hosted } = useTenant();
  return (
    <AuthCard title="Forgot your password?" testid="forgot-password">
      <p className="hint">
        No email is sent: LiteGen has no mail service. Ask an admin of your organization for a password reset
        link. They make one where they manage its people, and it lets you set a new password once, until it
        expires.{hosted !== false && ' If you own the organization, ask whoever runs this gateway.'}
      </p>
      {hosted === false && (
        <p className="hint" data-testid="forgot-master-key">
          If you run this gateway, you can make one yourself: sign in with its master key (<code>LITEGEN__MASTER_KEY</code> in its <code>.env</code>), under
          “Use an API key”, and press Reset password beside your name under Users.
        </p>
      )}
      <p className="hint">If you signed in with GitHub or Google, sign in with it again instead.</p>
      <div className="auth-switch-link"><Link to="/login" data-testid="forgot-back">Back to sign in</Link></div>
    </AuthCard>
  );
}
