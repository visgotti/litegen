import { useState, type FormEvent } from 'react';
import { Link, useNavigate } from 'react-router-dom';
import AuthCard from '../components/AuthCard';
import ErrorBanner from '../components/ErrorBanner';
import NewPassword from '../components/NewPassword';
import Field from '../components/Field';
import KeySignIn from '../components/KeySignIn';
import OAuthButton from '../components/OAuthButton';
import { useTenant } from '../context/tenant';
import { client, leaveToSignIn } from '../sdk-client';
import { signUpAs } from './auth-config';
import { safeNext } from './safe-next';
import { PROVIDER_NAME, signupRefusal, socialProviders } from './sign-in-words';

/** A new account, and its organization; on a gateway of one organization the first account, which owns it. */
export default function Signup() {
  const navigate = useNavigate();
  const { signedIn, config, hosted } = useTenant();
  const next = safeNext(new URLSearchParams(window.location.search).get('next'), window.location.origin);
  const [email, setEmail] = useState('');
  const [orgName, setOrgName] = useState('');
  const [password, setPassword] = useState('');
  const [again, setAgain] = useState('');
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const signUp = signUpAs(config, hosted);
  // GitHub and Google sign in to an account there is: neither makes the first.
  const providers = signUp === 'first' ? [] : socialProviders(config.providers_enabled);
  const toSignIn = `/login${window.location.search}`;

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    // A typo guard, not a rule: what a password must be is the server's to say.
    if (password !== again) {
      setError('Passwords do not match');
      return;
    }
    setBusy(true);
    setError('');
    try {
      const org = orgName.trim();
      await client.auth.signup({ email, password, ...(org ? { org_name: org } : {}) });
      await signedIn();
      navigate(next);
    } catch (err) {
      setError(signupRefusal(err));
    } finally {
      setBusy(false);
    }
  };

  if (signUp === 'closed') {
    return (
      <AuthCard title="Joining takes an invitation">
        <p className="hint" data-testid="signup-closed">
          This gateway takes no sign-ups. Ask one of its admins for an invitation: the link they give you opens the form to join.
        </p>
        <div className="auth-switch-link">Already have an account? <Link to={toSignIn} data-testid="signup-login-link">Sign in</Link></div>
      </AuthCard>
    );
  }
  return (
    <AuthCard title={signUp === 'first' ? 'Create the first account' : 'Create your account'}>
      {signUp === 'first' && <p className="hint">Nobody has an account on this gateway yet. The first one owns it, and invites the others.</p>}
      {config.password_enabled && (
        <form className="form-stack" onSubmit={submit}>
          <Field label="Email">
            <input className="input" data-testid="signup-email" type="email" autoComplete="username" value={email} onChange={e => setEmail(e.target.value)}
              placeholder="you@example.com" required />
          </Field>
          {signUp !== 'first' && (
            <Field label="Organization name (optional)">
              <input className="input" data-testid="signup-org-name" type="text" autoComplete="organization" value={orgName} onChange={e => setOrgName(e.target.value)}
                placeholder="Acme Inc." />
            </Field>
          )}
          <NewPassword tid="signup" label="Password" confirmLabel="Confirm password" value={password} again={again} onChange={setPassword} onAgain={setAgain} />
          <ErrorBanner error={error} testid="signup-error" />
          <button className="btn btn-primary" data-testid="signup-submit" type="submit" disabled={busy}>{busy ? 'Creating account…' : 'Create account'}</button>
        </form>
      )}

      {providers.length > 0 && (
        <div className="auth-providers">
          {config.password_enabled && <div className="auth-switch-link">or continue with</div>}
          {providers.map(p => (
            <OAuthButton key={p} provider={p} testid={`oauth-${p}`} label={`Sign up with ${PROVIDER_NAME[p]}`} onClick={() => leaveToSignIn(p, { next })} />
          ))}
        </div>
      )}

      {signUp === 'first' ? <KeySignIn next={next} /> : (
        <div className="auth-switch-link">Already have an account? <Link to={toSignIn} data-testid="signup-login-link">Sign in</Link></div>
      )}
    </AuthCard>
  );
}
