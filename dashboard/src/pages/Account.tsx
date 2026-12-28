import { useState, type FormEvent } from 'react';
import Card from '../components/Card';
import ErrorBanner from '../components/ErrorBanner';
import Field from '../components/Field';
import NewPassword from '../components/NewPassword';
import OAuthButton from '../components/OAuthButton';
import PageHead from '../components/PageHead';
import RoleBadge from '../components/RoleBadge';
import When from '../components/When';
import { useConfirm } from '../components/confirm';
import { useTenant } from '../context/tenant';
import { statusOf } from '../errors';
import { useAction } from '../hooks/useAction';
import { useLoad } from '../hooks/useLoad';
import { client } from '../sdk-client';
import { browserName } from './browser-name';
import { PROVIDER_NAME, disconnectRefusal, socialProviders, socialRefusal, type SocialProvider } from './sign-in-words';

/** The signed-in person's own account: how they sign in, and where they are signed in. */
export default function Account() {
  const { user, who } = useTenant();
  const org = who?.kind === 'person' ? who.org : null;
  const account = useLoad('account', signal => client.account.get(signal));
  const [changingEmail, setChangingEmail] = useState(false);

  return (
    <div className="narrow">
      <PageHead />
      <Card title="Profile">
        <dl className="facts">
          <dt>Email</dt>
          <dd>
            <span data-testid="account-email">{user?.email}</span>{' '}
            {/* It takes the password, which an account made with GitHub or Google has none of. */}
            {account.data?.has_password && !changingEmail && (
              <button type="button" className="link-button" data-testid="account-email-change" onClick={() => setChangingEmail(true)}>Change</button>
            )}
          </dd>
          <dt>Role</dt>
          <dd data-testid="account-role">{org ? <><RoleBadge role={org.role} /> in {org.name}</> : 'In no organization yet'}</dd>
        </dl>
        {changingEmail && <ChangeEmail onDone={() => setChangingEmail(false)} />}
      </Card>
      <ErrorBanner error={account.error} testid="account-error" onRetry={account.reload} />
      {account.data && <SocialSignIns connectedTo={account.data.connected_providers} onChanged={account.reload} />}
      {/* An account made with GitHub or Google has no password to change. */}
      {account.data?.has_password && <ChangePassword />}
      <Sessions />
    </div>
  );
}

/** Another address to sign in with, proved to be wanted by the password. */
function ChangeEmail({ onDone }: { onDone: () => void }) {
  const { refresh } = useTenant();
  const [email, setEmail] = useState('');
  const [password, setPassword] = useState('');
  const change = useAction();
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    const changed = await change.run(async () => {
      await client.account.patch({ email: email.trim(), current_password: password });
      await refresh();
    }, { done: 'Email changed: sign in with the new one from now on. Your other sign-ins have ended.' });
    if (changed) onDone();
  };
  return (
    <form className="form-stack form-narrow page-section" onSubmit={submit}>
      <Field label="New email">
        <input className="input" data-testid="account-new-email" type="email" autoComplete="email" autoFocus value={email} onChange={e => setEmail(e.target.value)} placeholder="you@example.com" required />
      </Field>
      <Field label="Current password">
        <input className="input" data-testid="account-email-password" type="password" autoComplete="current-password" value={password} onChange={e => setPassword(e.target.value)} placeholder="••••••••••••" required />
      </Field>
      <ErrorBanner error={change.error} testid="account-email-error" />
      <div className="row-actions">
        <button type="submit" className="btn btn-primary" data-testid="account-email-save" disabled={change.busy}>{change.busy ? 'Changing…' : 'Change email'}</button>
        <button type="button" className="btn" onClick={onDone}>Cancel</button>
      </div>
    </form>
  );
}

function SocialSignIns({ connectedTo, onChanged }: { connectedTo: readonly string[]; onChanged: () => void }) {
  const { config } = useTenant();
  const query = new URLSearchParams(window.location.search);
  const change = useAction();
  const confirm = useConfirm();
  const connected = socialProviders(connectedTo);
  const others = socialProviders(config.providers_enabled).filter(p => !connected.includes(p));
  if (connected.length + others.length === 0) return null;
  const refused = query.get('connect_error');
  const done = connected.filter(p => p === query.get('connected'));

  const disconnect = async (p: SocialProvider) => {
    const name = PROVIDER_NAME[p];
    const yes = await confirm({
      title: `Disconnect ${name}?`,
      body: `You can’t sign in with ${name} any more, until you connect it again. Your other sign-ins end at once: everywhere but in this browser.`,
      action: `Disconnect ${name}`,
    });
    if (!yes) return;
    await change.run(async () => {
      try {
        await client.account.disconnect(p);
      } catch (e) {
        throw new Error(disconnectRefusal(e, p, config.providers_enabled), { cause: e });
      }
    }, { done: `${name} disconnected. Your other sign-ins have ended.` });
    onChanged();
  };

  return (
    <Card title="Sign in with GitHub or Google">
      {done.map(p => (
        <div key={p} className="notice notice-good" data-testid="account-connected-notice">{PROVIDER_NAME[p]} is connected: you can sign in with it from now on.</div>
      ))}
      <ErrorBanner error={change.error || (refused ? socialRefusal(refused, 'connect') : '')} testid="account-connect-error" />
      <div className="form-stack">
        {connected.map(p => (
          <div key={p} className="list-row" data-testid={`account-connected-${p}`}>
            <span>{PROVIDER_NAME[p]}: connected</span>
            <button type="button" className="btn btn-danger btn-small" data-testid={`account-disconnect-${p}`} disabled={change.busy} onClick={() => void disconnect(p)}>Disconnect</button>
          </div>
        ))}
        {others.map(p => (
          <OAuthButton key={p} provider={p} testid={`account-connect-${p}`} label={`Connect ${PROVIDER_NAME[p]}`} disabled={change.busy}
            onClick={() => void change.run(async () => {
              const { authorize_url } = await client.account.connect(p);
              window.location.assign(authorize_url);
            })} />
        ))}
      </div>
    </Card>
  );
}

function ChangePassword() {
  const [current, setCurrent] = useState('');
  const [password, setPassword] = useState('');
  const [again, setAgain] = useState('');
  const change = useAction();

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    // A typo guard, not a rule: what a password must be is the server's to say.
    if (password !== again) {
      change.setError('Passwords do not match');
      return;
    }
    const changed = await change.run(
      () => client.account.patch({ current_password: current, new_password: password }),
      { done: 'Password changed. Your other sign-ins have ended.' },
    );
    if (!changed) return;
    setCurrent('');
    setPassword('');
    setAgain('');
  };

  return (
    <Card title="Change password">
      <form className="form-stack form-narrow" onSubmit={submit}>
        <Field label="Current password">
          <input className="input" data-testid="account-current-password" type="password" autoComplete="current-password" value={current}
            onChange={e => setCurrent(e.target.value)} placeholder="••••••••••••" required />
        </Field>
        <NewPassword tid="account" label="New password" confirmLabel="Confirm new password" value={password} again={again} onChange={setPassword} onAgain={setAgain} />
        <ErrorBanner error={change.error} testid="account-password-error" />
        <button className="btn btn-primary" data-testid="account-change-password-submit" type="submit" disabled={change.busy}>
          {change.busy ? 'Changing…' : 'Change password'}
        </button>
      </form>
    </Card>
  );
}

function Sessions() {
  const sessions = useLoad('sessions', signal => client.account.listSessions(signal));
  const end = useAction();
  const others = sessions.data?.filter(s => !s.current) ?? [];
  const endOthers = async () => {
    await end.run(async () => {
      for (const { id } of others) {
        // One may have ended by itself since the list was read.
        await client.account.revokeSession(id).catch((e: unknown) => { if (statusOf(e) !== 404) throw e; });
      }
    }, { done: 'Signed out everywhere else' });
    sessions.reload();
  };

  return (
    <Card title="Where you are signed in" beside={others.length > 1 && (
      <button type="button" className="btn btn-small" data-testid="account-sign-out-others" disabled={end.busy} onClick={() => void endOthers()}>Sign out everywhere else</button>
    )}>
      <ErrorBanner error={sessions.error} testid="account-sessions-error" onRetry={sessions.reload} />
      <ErrorBanner error={end.error} testid="account-session-error" />
      {sessions.loading && <div className="muted">Loading…</div>}
      {sessions.data && sessions.data.length > 0 && (
        <div className="form-stack" data-testid="account-sessions-table">
          {sessions.data.map(s => (
            <div key={s.id} className="list-row" data-testid={`account-session-row-${s.id}`}>
              <div>
                <div title={s.user_agent ?? undefined}>{browserName(s.user_agent)}</div>
                <div className="muted small">{s.ip ?? 'Unknown address'} · signed in <When at={s.created_at} as="ago" /></div>
              </div>
              {s.current ? <span className="badge healthy" data-testid="account-session-current">this browser</span> : (
                <button type="button" className="btn btn-small" data-testid={`account-revoke-session-${s.id}`} disabled={end.busy}
                  onClick={() => void end.run(() => client.account.revokeSession(s.id), { done: 'Signed out there', on: s.id }).then(ok => { if (ok) sessions.reload(); })}>
                  {end.busyOn === s.id ? 'Signing out…' : 'Sign out'}
                </button>
              )}
            </div>
          ))}
        </div>
      )}
    </Card>
  );
}
