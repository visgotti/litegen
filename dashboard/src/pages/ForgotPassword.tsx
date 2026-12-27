import { Link } from 'react-router-dom';
import AuthCard from '../components/AuthCard';

/**
 * Where "Forgot password?" leads. litegen sends no email, so there is no form
 * to fill in here: an admin of the person's organization makes a reset link
 * and hands it over, and the link opens this dashboard's reset page.
 */
export default function ForgotPassword() {
  return (
    <AuthCard title="Forgot your password?" testid="forgot-password">
      <p className="mg-hint">
        No email is sent: litegen has no mail service. Ask an admin of your organization for a password reset
        link. They make one where they manage its people, and it lets you set a new password once, until it
        expires.
      </p>
      <p className="mg-hint">If you signed in with GitHub or Google, sign in with it again instead.</p>
      <div className="auth-switch-link"><Link to="/login" data-testid="forgot-back">Back to sign in</Link></div>
    </AuthCard>
  );
}
