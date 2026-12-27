import { useState, type FormEvent } from 'react';
import { Link, useNavigate, useParams } from 'react-router-dom';
import AuthCard from '../components/AuthCard';
import ErrorBanner from '../components/ErrorBanner';
import NewPassword from '../components/NewPassword';
import OAuthButton from '../components/OAuthButton';
import RoleBadge from '../components/RoleBadge';
import { showToast } from '../components/toast-store';
import { useTenant } from '../context/tenant';
import { statusOf } from '../errors';
import { useAction } from '../hooks/useAction';
import { useLoad } from '../hooks/useLoad';
import { client, leaveToSignIn, sessionClient } from '../sdk-client';
import { PROVIDER_NAME, socialProviders, socialRefusal } from './sign-in-words';

type Invitation = Awaited<ReturnType<typeof client.auth.getInvitation>> & { org_name?: string | null; invited_by?: string | null };

/** An invitation's link (`/invite/:token`): to what, from whom and for whom it is, and the way to join for whoever opened it. */
export default function AcceptInvite() {
  const { token = '' } = useParams<{ token: string }>();
  const { signIn, user, hosted } = useTenant();
  // Null is the server's word that no invitation has this link: any other
  // failure says nothing about the link, and can be tried again.
  const invitation = useLoad(token, async (signal): Promise<Invitation | null> => {
    try {
      return await client.auth.getInvitation(token, signal);
    } catch (e) {
      const status = statusOf(e);
      if (status !== undefined && status >= 400 && status < 500 && status !== 429) return null;
      throw e;
    }
  });

  if (invitation.data === null) {
    return (
      <AuthCard title="Invitation not found">
        <p className="mg-hint">This invitation link is invalid, was already used, or has expired. Ask for a new one.</p>
        <div className="auth-switch-link"><Link to="/login">Back to sign in</Link></div>
      </AuthCard>
    );
  }
  // Which way there is to join depends on who is signed in here.
  if (invitation.data === undefined || signIn === 'checking') {
    return (
      <AuthCard title="Accept invitation">
        {!invitation.error && <p className="mg-hint">Loading invitation…</p>}
        <ErrorBanner error={invitation.error} testid="invite-load-error" onRetry={invitation.reload} />
      </AuthCard>
    );
  }
  const { email, role, org_name, invited_by } = invitation.data;
  return (
    <AuthCard title="Accept invitation">
      <dl className="facts">
        {/* A gateway of one organization is that organization, whatever it is called. */}
        {hosted && org_name && <><dt>Organization</dt><dd data-testid="accept-org">{org_name}</dd></>}
        {invited_by && <><dt>From</dt><dd data-testid="accept-from">{invited_by}</dd></>}
        <dt>Email</dt><dd data-testid="accept-email">{email}</dd>
        <dt>Role</dt><dd data-testid="accept-role"><RoleBadge role={role} /></dd>
      </dl>
      {!user ? <JoinAsNew token={token} />
        : user.email.toLowerCase() === email.toLowerCase() ? <Join token={token} email={user.email} />
          : <SomebodyElse email={email} signedInAs={user.email} />}
    </AuthCard>
  );
}

/** Signed in as the one invited: the sign-in is proof enough. */
function Join({ token, email }: { token: string; email: string }) {
  const navigate = useNavigate();
  const { refresh, switchOrg } = useTenant();
  const join = useAction();
  const press = async () => {
    const joined = await join.run(async () => {
      const org = await sessionClient.account.acceptInvitation(token);
      await refresh();
      await switchOrg(org.id);
      showToast(`You joined ${org.name}`);
    });
    if (joined) navigate('/');
  };
  return (
    <div className="form-stack">
      <ErrorBanner error={join.error} testid="accept-error" />
      <button type="button" className="btn btn-primary" data-testid="accept-join" disabled={join.busy} onClick={() => void press()}>{join.busy ? 'Joining…' : `Join as ${email}`}</button>
    </div>
  );
}

function SomebodyElse({ email, signedInAs }: { email: string; signedInAs: string }) {
  const { signOut } = useTenant();
  const leave = useAction();
  return (
    <div className="form-stack">
      <p className="notice notice-warn" data-testid="accept-other-account">This invitation is for {email}, and you are signed in as {signedInAs}. Sign out to join as {email}.</p>
      <ErrorBanner error={leave.error} testid="accept-error" />
      <button type="button" className="btn btn-primary" data-testid="accept-signout" disabled={leave.busy}
        onClick={() => void leave.run(async () => { const why = await signOut(); if (why) throw new Error(why); })}>Sign out</button>
      <div className="auth-switch-link"><Link to="/">Back to the dashboard</Link></div>
    </div>
  );
}

/** Nobody signed in: a new account, with a provider or a password. Whoever has one signs in to it first, and comes back here. */
function JoinAsNew({ token }: { token: string }) {
  const navigate = useNavigate();
  const { signedIn, config } = useTenant();
  const [password, setPassword] = useState('');
  const [again, setAgain] = useState('');
  const accept = useAction();
  const refused = new URLSearchParams(window.location.search).get('invite_error');
  const providers = socialProviders(config.providers_enabled);
  const named = providers.map(p => PROVIDER_NAME[p]).join(' or ');

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    // A typo guard, not a rule: what a password must be is the server's to say.
    if (password !== again) {
      accept.setError('Passwords do not match');
      return;
    }
    const joined = await accept.run(async () => {
      await client.auth.acceptInvitation(token, { password });
      await signedIn();
    });
    if (joined) navigate('/');
  };

  return (
    <>
      <p className="mg-hint" data-testid="accept-how">{!named ? 'Set the password you will sign in with.' : `Continue with ${named}${config.password_enabled ? ', or set a password' : ' to join'}.`}</p>
      <ErrorBanner error={refused ? socialRefusal(refused, 'invitation') : ''} testid="invite-error" />
      {providers.length > 0 && (
        <div className="auth-providers">
          {providers.map(p => (
            <OAuthButton key={p} provider={p} testid={`accept-oauth-${p}`} label={`Continue with ${PROVIDER_NAME[p]}`} onClick={() => leaveToSignIn(p, { invite: token, next: '/' })} />
          ))}
        </div>
      )}
      {config.password_enabled && (
        <form className="form-stack" onSubmit={submit}>
          <NewPassword tid="accept" label="Password" confirmLabel="Confirm password" value={password} again={again} onChange={setPassword} onAgain={setAgain} />
          <ErrorBanner error={accept.error} testid="accept-error" />
          <button className="btn btn-primary" data-testid="accept-submit" type="submit" disabled={accept.busy}>{accept.busy ? 'Setting up account…' : 'Set password & join'}</button>
        </form>
      )}
      <div className="auth-switch-link">
        Have an account here already? <Link to={`/login?next=${encodeURIComponent(`/invite/${token}`)}`} data-testid="accept-sign-in">Sign in</Link>
      </div>
    </>
  );
}
