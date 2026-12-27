import { useState, type FormEvent } from 'react';
import { useNavigate } from 'react-router-dom';
import { useTenant } from '../context/tenant';
import { statusOf } from '../errors';
import { useAction } from '../hooks/useAction';
import ErrorBanner from './ErrorBanner';
import Field from './Field';

/** Signing in with the gateway's admin key, or an organization's API key: checked with the server before it is kept. */
export default function KeySignIn({ next }: { next: string }) {
  const navigate = useNavigate();
  const { signInWithKey } = useTenant();
  const [open, setOpen] = useState(false);
  const [key, setKey] = useState('');
  const check = useAction();

  if (!open) {
    return (
      <div className="auth-switch-link">
        <button type="button" className="link-button" data-testid="login-use-key" onClick={() => setOpen(true)}>Use an API key</button>
      </div>
    );
  }
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    const kept = await check.run(async () => {
      try {
        await signInWithKey(key.trim());
      } catch (err) {
        if (statusOf(err) === 401) throw new Error('LiteGen does not accept this key: it is mistyped, or was revoked, blocked or expired.', { cause: err });
        throw err;
      }
    });
    if (kept) navigate(next);
  };
  return (
    <form className="form-stack auth-key" onSubmit={submit}>
      <Field label="API key">
        <input className="input" data-testid="login-key" type="password" autoComplete="off" autoFocus value={key} onChange={e => setKey(e.target.value)} required />
      </Field>
      <p className="mg-hint">The gateway&apos;s master key, or one of your organization&apos;s keys. This browser keeps it until you sign out.</p>
      <ErrorBanner error={check.error} testid="login-key-error" />
      <button className="btn btn-secondary" data-testid="login-key-submit" type="submit" disabled={check.busy}>{check.busy ? 'Checking…' : 'Sign in with this key'}</button>
    </form>
  );
}
