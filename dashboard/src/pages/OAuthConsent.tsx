import { useState } from 'react';
import { useLocation, useNavigate, useSearchParams } from 'react-router-dom';
import type { OAuthRedirect, OAuthRequestView } from '@litegen/sdk';
import AuthCard from '../components/AuthCard';
import ErrorBanner from '../components/ErrorBanner';
import Field from '../components/Field';
import { useTenant } from '../context/tenant';
import { useAction } from '../hooks/useAction';
import { useLoad } from '../hooks/useLoad';
import { client } from '../sdk-client';
import { approveBody, choiceForOrg, consentTitle, initialChoice, isOver, scopeRows, selectableOrgs, toggleScope } from './oauth-consent';
import './oauth-consent.css';

/** Who vouches for the app's name: its metadata document's host, or nobody. */
function provenance({ client: app }: OAuthRequestView): string {
  if (app.registration !== 'cimd') return "This app registered itself, so LiteGen can't vouch for its name.";
  return URL.canParse(app.client_id) ? `Published by ${new URL(app.client_id).host}.` : '';
}

/**
 * The MCP OAuth consent page. An app (ChatGPT, Claude, an IDE) sent the
 * person's browser here to ask for access to LiteGen; they pick the org and
 * app it acts in and the scopes it gets, then approve or deny, and go back to
 * the app.
 */
export default function OAuthConsent() {
  const id = useSearchParams()[0].get('request') || null;
  const { pathname, search } = useLocation();
  const navigate = useNavigate();
  const byKey = useTenant().who?.kind === 'key';
  // Null for a request that is over; every other failure can be tried again.
  const request = useLoad(byKey ? null : id, signal => client.oauth.getRequest(id!, signal).catch(nullIfOver));

  // A page that grants access must never act inside another site's frame.
  if (window.top !== window.self) {
    return <AuthCard title="Connect an app"><p className="notice notice-warn">For your safety, open this page in its own window to approve an app.</p></AuthCard>;
  }
  if (!id || request.data === null) {
    return (
      <AuthCard title="Connect an app">
        <p className="notice notice-warn" data-testid="consent-expired">This sign-in request has expired. Go back to the app and connect again.</p>
      </AuthCard>
    );
  }
  if (byKey) {
    return (
      <AuthCard title="Connect an app">
        <div className="form-stack">
          <p className="notice notice-warn" data-testid="consent-needs-account">A person connects an app, and this browser is signed in with an API key. Sign in with your account to go on; the key is then forgotten here.</p>
          <button type="button" className="btn btn-primary" data-testid="consent-sign-in" onClick={() => navigate(`/login?next=${encodeURIComponent(pathname + search)}`)}>Sign in with an account</button>
        </div>
      </AuthCard>
    );
  }
  if (!request.data) {
    return (
      <AuthCard title="Connect an app">
        {request.loading && <p className="mg-hint">Loading…</p>}
        <ErrorBanner error={request.error} testid="consent-error" onRetry={request.reload} />
      </AuthCard>
    );
  }
  return <Decision view={request.data} onOver={() => request.setData(null)} />;
}

function nullIfOver(e: unknown): null {
  if (isOver(e)) return null;
  throw e;
}

function Decision({ view, onOver }: { view: OAuthRequestView; onOver: () => void }) {
  const [choice, setChoice] = useState(() => initialChoice(view));
  const [leaving, setLeaving] = useState(false);
  const decide = useAction();
  const busy = decide.busy || leaving;
  const orgs = selectableOrgs(view);
  const org = orgs.find(o => o.id === choice?.orgId);

  const send = (answer: () => Promise<OAuthRedirect>) => decide.run(async () => {
    const back = await answer().catch(nullIfOver);
    if (!back) return onOver();
    setLeaving(true);
    window.location.assign(back.redirect_to);
  });

  return (
    <AuthCard wide title={<>
      {view.client.logo_uri && <img className="consent-logo" src={view.client.logo_uri} alt="" referrerPolicy="no-referrer" />}
      <span data-testid="consent-title">{consentTitle(view)}</span>
    </>}>
      <p className="mg-hint">
        {provenance(view)} After you decide, you go back to <strong data-testid="consent-redirect-host">{view.client.redirect_host}</strong>.
      </p>
      <div className="form-stack">
        {!choice ? (
          <p className="notice notice-warn" data-testid="consent-no-org">Your role in your organizations can&apos;t grant what this app asks for.</p>
        ) : (
          <>
            <Field label="Organization">
              <select className="input" data-testid="consent-org" value={choice.orgId} onChange={e => setChoice(choiceForOrg(view, e.target.value))}>
                {orgs.map(o => <option key={o.id} value={o.id}>{o.name} ({o.role})</option>)}
              </select>
            </Field>
            {org && org.apps.length > 0 && (
              <Field label="App it acts in">
                <select className="input" data-testid="consent-app" value={choice.appId ?? ''} onChange={e => setChoice({ ...choice, appId: e.target.value })}>
                  {org.apps.map(a => <option key={a.id} value={a.id}>{a.name}</option>)}
                </select>
              </Field>
            )}
            <ul className="consent-scopes" aria-label="What it may do">
              {scopeRows(view, choice.orgId).map(row => (
                <li key={row.scope}>
                  <label className="consent-scope">
                    <input type="checkbox" data-testid={`consent-scope-${row.scope}`} checked={choice.scopes.includes(row.scope)}
                      disabled={!row.grantable || busy} onChange={e => setChoice(toggleScope(view, choice, row.scope, e.target.checked))} />
                    <span>
                      {row.description}
                      <code>{row.scope}</code>
                      {!row.grantable && <em>Your role in this org can&apos;t grant this</em>}
                    </span>
                  </label>
                </li>
              ))}
            </ul>
          </>
        )}
        <ErrorBanner error={decide.error} testid="consent-error" />
        <div className="row-actions">
          {choice && (
            <button type="button" className="btn btn-primary" data-testid="consent-approve" disabled={busy || choice.scopes.length === 0}
              onClick={() => void send(() => client.oauth.approveRequest(view.id, approveBody(choice)))}>
              {busy ? 'Working…' : 'Approve'}
            </button>
          )}
          <button type="button" className="btn btn-secondary" data-testid="consent-deny" disabled={busy} onClick={() => void send(() => client.oauth.denyRequest(view.id))}>Deny</button>
        </div>
      </div>
    </AuthCard>
  );
}
