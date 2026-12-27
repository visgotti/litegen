import { useState, type FormEvent } from 'react';
import { Link, useNavigate, useParams } from 'react-router-dom';
import AuthCard from '../components/AuthCard';
import ErrorBanner from '../components/ErrorBanner';
import NewPassword from '../components/NewPassword';
import { useAction } from '../hooks/useAction';
import { client } from '../sdk-client';

/**
 * A password reset link's page (`/reset-password/:token`): a new password,
 * sent with the link's token to `POST /v1/auth/password-reset/confirm`, then on
 * to sign in. Whether the link still works is the server's to say, in its words.
 */
export default function ResetPassword() {
  const { token = '' } = useParams<{ token: string }>();
  const navigate = useNavigate();
  const [password, setPassword] = useState('');
  const [again, setAgain] = useState('');
  const reset = useAction();

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    // A typo guard, not a rule: the two fields must match.
    if (password !== again) {
      reset.setError('Passwords do not match');
      return;
    }
    // The reset ends every session: the person signs in with the new password.
    if (await reset.run(() => client.auth.passwordResetConfirm({ token, new_password: password }))) navigate('/login?reset=done');
  };

  return (
    <AuthCard title="Set a new password">
      <form className="form-stack" onSubmit={submit}>
        <NewPassword tid="reset" label="New password" confirmLabel="Confirm the new password" value={password} again={again} onChange={setPassword} onAgain={setAgain} />
        <ErrorBanner error={reset.error} testid="reset-error" />
        <button className="btn btn-primary" data-testid="reset-submit" type="submit" disabled={reset.busy}>{reset.busy ? 'Setting the password…' : 'Set the password'}</button>
      </form>
      <div className="auth-switch-link"><Link to="/login" data-testid="reset-back">Back to sign in</Link></div>
    </AuthCard>
  );
}
