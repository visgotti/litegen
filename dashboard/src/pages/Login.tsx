import { useState, type FormEvent } from 'react';
import { Link, Navigate, useNavigate } from 'react-router-dom';
import AuthCard from '../components/AuthCard';
import ErrorBanner from '../components/ErrorBanner';
import Field from '../components/Field';
import KeySignIn from '../components/KeySignIn';
import OAuthButton from '../components/OAuthButton';
import { useTenant } from '../context/tenant';
import { client, leaveToSignIn } from '../sdk-client';
import { signUpAs } from './auth-config';
import { safeNext } from './safe-next';
import { PROVIDER_NAME, loginRefusal, socialProviders, socialRefusal } from './sign-in-words';

/** Sign in: with a password, with GitHub or Google, or with an API key. */
export default function Login() {
  const navigate = useNavigate();
  const { signedIn, config, hosted } = useTenant();
  const query = new URLSearchParams(window.location.search);
  const next = safeNext(query.get('next'), window.location.origin);
  const [email, setEmail] = useState('');
  const [password, setPassword] = useState('');
  const [busy, setBusy] = useState(false);
  // What GitHub's or Google's sign-in came back with, until something newer is said.
  const [error, setError] = useState(() => (query.get('error') ? socialRefusal(query.get('error')!) : ''));
  const providers = socialProviders(config.providers_enabled);
  const signUp = signUpAs(config, hosted);
  const toSignUp = `/signup${next === '/' ? '' : `?next=${encodeURIComponent(next)}`}`;

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError('');
    try {
      await client.auth.login({ email, password });
      await signedIn();
      navigate(next);
    } catch (err) {
      setError(loginRefusal(err));
    } finally {
      setBusy(false);
    }
  };

  // Nobody can sign in where nobody has an account.
  if (signUp === 'first') return <Navigate to={toSignUp} replace />;
  return (
    <AuthCard title="Sign in">
      {/* Back from a reset link's page (`/reset-password/:token`). */}
      {query.get('reset') === 'done' && (
        <div className="notice notice-good" data-testid="login-notice">Password changed: sign in with the new one.</div>
      )}
      <ErrorBanner error={error} testid="login-error" />

      {config.password_enabled && (
        <form className="form-stack" onSubmit={submit}>
          <Field label="Email">
            <input className="input" data-testid="login-email" type="email" autoComplete="username" value={email} onChange={e => setEmail(e.target.value)}
              placeholder="you@example.com" required />
          </Field>
          <Field label="Password">
            <input className="input" data-testid="login-password" type="password" autoComplete="current-password" value={password}
              onChange={e => setPassword(e.target.value)} placeholder="••••••••••••" required />
          </Field>
          <button className="btn btn-primary" data-testid="login-submit" type="submit" disabled={busy}>{busy ? 'Signing in…' : 'Sign in'}</button>
        </form>
      )}

      {providers.length > 0 && (
        <div className="auth-providers">
          {config.password_enabled && <div className="auth-switch-link">or continue with</div>}
          {providers.map(p => (
            <OAuthButton key={p} provider={p} testid={`oauth-${p}`} label={`Sign in with ${PROVIDER_NAME[p]}`} onClick={() => leaveToSignIn(p, { next })} />
          ))}
        </div>
      )}

      {config.password_enabled && (
        <div className="auth-switch-link"><Link to="/forgot-password" data-testid="login-forgot-link">Forgot password?</Link></div>
      )}
      <div className="auth-switch-link">
        {signUp === 'closed' ? <span data-testid="login-by-invitation">New here? Ask an admin of this gateway for an invitation.</span>
          : <>Don’t have an account? <Link to={toSignUp} data-testid="login-signup-link">Sign up</Link></>}
      </div>
      <KeySignIn next={next} />
    </AuthCard>
  );
}
