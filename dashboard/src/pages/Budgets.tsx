import { useRef, useState, type RefObject } from 'react';
import { Link, useNavigate, useSearchParams } from 'react-router-dom';
import ErrorBanner from '../components/ErrorBanner';
import LimitsEditor, { BudgetMeter } from '../components/LimitsEditor';
import Pager from '../components/Pager';
import Table from '../components/Table';
import { allowedLabel, entityLabel, orNull } from '../components/limits';
import { keyChoices, shortId } from '../components/requests';
import { useCan } from '../components/useCan';
import { useTenant } from '../context/tenant';
import { useLoad } from '../hooks/useLoad';
import { readOrgCap } from '../org-cap';
import { queryOf } from '../query';
import type { ListedLimits } from '../reads';
import { clientHere } from '../sdk-client';
import { ownLimits } from './key-quota';
import '../management.css';

const TYPE_LABEL: Record<string, string> = {
  org: 'Organization',
  app: 'Application',
  member: 'Member',
  key: 'API key',
  end_user: 'End user',
  org_cap: 'This gateway',
};

/** Budgets and limits for the active org, its app, its members and its keys. */
export default function Budgets() {
  const { activeOrg, activeApp, apps } = useTenant();
  // A key's limits name no organization: they are saved in the one they were opened in.
  const [client] = useState(clientHere);
  // Each budget is changed only by a role that may set it: an org's takes
  // org:write, an app's app:write, a member's member:write, a key's the key
  // write the role has.
  const can = useCan();
  const canKeys = can('key:write:any') || can('key:write:own');
  // An API key without the admin scope reads no keys.
  const mayKeys = can('key:read:any') || can('key:read:own');
  const [page, setPage] = useState(1);
  const rows = useLoad(`limits:${page}`, signal => client.limits.listPage({ page, perPage: 50 }, signal));
  const limits: ListedLimits[] = rows.data?.data ?? [];
  const cap = useLoad('org-cap', readOrgCap);
  // Every model served: the allowlist here is what hides the others elsewhere.
  const models = useLoad('models', signal => client.models.list({ all: true }, signal));
  const members = useLoad(activeOrg && 'members', signal => client.orgs.members.list(activeOrg!, signal));
  const keys = useLoad(mayKeys ? 'keys' : null, signal => client.keys.list(signal));
  // Whose budget is open is in the address, so that a key, and a row of the list, lead to it.
  const [params, setParams] = useSearchParams();
  const navigate = useNavigate();
  const [askedMember, askedKey] = [params.get('member') ?? '', params.get('key') ?? ''];
  const memberId = askedMember || members.data?.[0]?.user_id;
  const choices = keyChoices(keys.data ?? []);
  const keyId = askedKey || choices[0]?.value;
  const key = keys.data?.find(k => k.id === keyId);
  const [orgForm, appForm] = [useRef<HTMLDivElement>(null), useRef<HTMLDivElement>(null)];
  const pick = (whose: 'member' | 'key', id: string) => setParams({ [whose]: id });

  // An organization's, an application's and a key's id stand alone; a member's behind the organization's.
  const idOf = (r: ListedLimits) => (r.entity_type === 'member' || r.entity_type === 'end_user' ? r.entity_id.slice(r.entity_id.indexOf(':') + 1) : r.entity_id);
  const intoView = (form: RefObject<HTMLDivElement | null>) => form.current?.scrollIntoView({ block: 'nearest' });
  /** What a press on a row leads to: the form of whom it holds. The gateway's own row, and another application's, have none here. */
  const formOf = (r: ListedLimits): (() => void) | undefined => ({
    org: () => intoView(orgForm),
    app: r.entity_id === activeApp ? () => intoView(appForm) : undefined,
    member: activeOrg ? () => pick('member', idOf(r)) : undefined,
    key: () => pick('key', r.entity_id),
    end_user: () => void navigate(`/end-users?${queryOf({ id: idOf(r) })}`),
    org_cap: undefined,
  })[r.entity_type];

  const memberName = members.data?.find(m => m.user_id === memberId)?.email ?? (memberId ? shortId(memberId) : '');
  const keyName = key?.name ?? limits.find(r => r.entity_type === 'key' && r.entity_id === keyId)?.entity_name ?? (keyId ? shortId(keyId) : '');
  const held = (keys.data ?? []).filter(k => k.status !== 'revoked' && ownLimits(k)).length;

  return (
    <div>
      <h2 className="page-title">Budgets &amp; limits</h2>
      <p className="mg-hint">
        Spend caps with reset windows, soft-budget alerts, model allowlists and rate limits. Every request is checked
        against its key, member, application and organization — the strictest limit wins.
      </p>

      {!rows.error && <ErrorBanner error={cap.error} testid="org-cap-error" onRetry={cap.reload} />}
      {cap.data && (
        <div className="mg-card" data-testid="org-cap">
          <div className="mg-card-head"><h3>What this gateway lets your organization use</h3></div>
          <p className="mg-hint">
            Set by whoever runs this gateway: only they can change it. The budget counts what runs on the gateway&apos;s vendor keys. What
            runs on a vendor key of your own (Providers) costs nothing of it.
          </p>
          {cap.data.max_budget_usd === 0
            ? <p data-testid="org-cap-closed">The gateway&apos;s vendor keys are closed to your organization. It can use the vendors it has a key of its own for, stored under Providers.</p>
            : <BudgetMeter limits={cap.data} testid="org-cap-meter" />}
          {(cap.data.rpm_limit != null || cap.data.max_parallel_requests != null || cap.data.allowed_models) && (
            <p className="mg-muted mg-small" data-testid="org-cap-rest">
              {[
                cap.data.rpm_limit != null && `${cap.data.rpm_limit.toLocaleString()} request${cap.data.rpm_limit === 1 ? '' : 's'} a minute`,
                cap.data.max_parallel_requests != null && `${cap.data.max_parallel_requests.toLocaleString()} at once`,
                cap.data.allowed_models && allowedLabel(cap.data.allowed_models),
              ].filter(Boolean).join(' · ')}
            </p>
          )}
        </div>
      )}

      <div className="mg-card" data-testid="limits-overview">
        <div className="mg-card-head"><h3>All limits in this organization</h3></div>
        <ErrorBanner intoView={!rows.data} error={rows.error} testid="limits-error" onRetry={() => { rows.reload(); cap.reload(); }} />
        {rows.loading && <div className="mg-muted">Loading…</div>}
        {rows.data && limits.length === 0 && <div className="mg-muted" data-testid="limits-empty">No limits set yet.</div>}
        {limits.length > 0 && (
          <Table rows={limits} idOf={r => `${r.entity_type}:${r.entity_id}`} rowTestid={r => `limits-row-${r.entity_type}`} busy={rows.pending} empty=""
            opens={{ onPress: r => formOf(r)?.(), only: r => formOf(r) !== undefined, label: r => `Change the limits of ${r.entity_name ?? idOf(r)}` }}
            columns={[
              { head: 'Who', share: 50, cell: r => <><span title={entityLabel(r)}>{entityLabel(r)}</span><span className="mg-muted mg-small">{TYPE_LABEL[r.entity_type] ?? r.entity_type}</span></> },
              {
                head: 'Budget',
                cell: r => {
                  const own = r.entity_type === 'key' && keys.data?.find(k => k.id === r.entity_id);
                  return <div style={{ minWidth: 'min(260px, 48vw)' }}><BudgetMeter limits={r} />{own && ownLimits(own) && <div className="mg-muted mg-small">By itself: {ownLimits(own)}.</div>}</div>;
                },
              },
              { head: 'RPM', phone: false, cell: r => r.rpm_limit?.toLocaleString() ?? '—' },
              { head: 'Parallel', phone: false, cell: r => r.max_parallel_requests?.toLocaleString() ?? '—' },
              { head: 'Models', phone: false, cell: r => r.allowed_models?.length ?? 'all' },
            ]} />
        )}
        {held > 0 && (
          <p className="mg-muted mg-small">
            {held === 1 ? '1 API key has a quota or a rate of its own' : `${held} API keys have quotas or rates of their own`}, set on the <Link className="text-link" to="/keys">API Keys</Link> page. That holds as well.
          </p>
        )}
        {rows.data && <Pager testid="limits" page={page} pages={rows.data.total_pages} onPage={setPage} />}
      </div>

      {activeOrg ? (
        <>
          <div ref={orgForm}>
            <LimitsEditor
              testid="org-limits" of={activeOrg} title="Organization budget" models={models} readOnly={!can('org:write')} onChange={rows.reload}
              load={signal => orNull(client.orgs.limits.get(activeOrg, signal))}
              save={b => client.orgs.limits.set(activeOrg, b)}
              remove={() => client.orgs.limits.delete(activeOrg)}
              resetSpend={() => client.orgs.limits.resetSpend(activeOrg)}
            />
          </div>
          {activeApp && (
            <div ref={appForm}>
              <LimitsEditor
                testid="app-limits" of={activeApp} title={`Application budget — ${apps.find(a => a.id === activeApp)?.name ?? shortId(activeApp)}`} models={models} readOnly={!can('app:write')} onChange={rows.reload}
                load={signal => orNull(client.apps.limits.get(activeApp, signal))}
                save={b => client.apps.limits.set(activeApp, b)}
                remove={() => client.apps.limits.delete(activeApp)}
                resetSpend={() => client.apps.limits.resetSpend(activeApp)}
              />
            </div>
          )}
          <ErrorBanner error={members.error} testid="budget-members-error" onRetry={members.reload} />
          <div className="mg-row">
            <label>
              Member
              <select className="input" value={memberId ?? ''} data-testid="member-select" onChange={e => pick('member', e.target.value)}>
                {(members.data ?? []).map(m => <option key={m.user_id} value={m.user_id}>{m.email} ({m.role})</option>)}
              </select>
            </label>
          </div>
          {memberId && (
            <LimitsEditor
              testid="member-limits" of={memberId} title={`Member budget — ${memberName}`} models={models} readOnly={!can('member:write')} onChange={rows.reload} ledTo={askedMember !== ''}
              load={signal => orNull(client.orgs.memberLimits.get(activeOrg, memberId, signal))}
              save={b => client.orgs.memberLimits.set(activeOrg, memberId, b)}
              remove={() => client.orgs.memberLimits.delete(activeOrg, memberId)}
              resetSpend={() => client.orgs.memberLimits.resetSpend(activeOrg, memberId)}
            />
          )}
        </>
      ) : (
        <p className="mg-hint" data-testid="budgets-keys-only">
          {canKeys ? 'Signed in with an API key, you can set the budgets of keys here. The organization’s' : 'Signed in with an API key, you read the budgets here. The organization’s'}, its
          applications&apos; and its members&apos; are set by an owner or admin signed in with an account.
        </p>
      )}

      {mayKeys && (
        <>
          <ErrorBanner error={keys.error} testid="budget-keys-error" onRetry={keys.reload} />
          <div className="mg-row">
            <label>
              API key
              <select className="input" value={keyId ?? ''} data-testid="key-select" onChange={e => pick('key', e.target.value)}>
                {choices.map(c => <option key={c.value} value={c.value}>{c.label}</option>)}
                {askedKey && !choices.some(c => c.value === askedKey) && <option value={askedKey}>{keyName}</option>}
              </select>
            </label>
          </div>
        </>
      )}
      {keyId && (
        <LimitsEditor
          testid="key-limits" of={keyId} title={`Key budget — ${keyName}`} models={models} readOnly={!canKeys} onChange={rows.reload} ledTo={askedKey !== ''}
          besides={key && ownLimits(key) && (
            <p className="mg-hint" data-testid="key-own-limits">By itself: {ownLimits(key)}, set on the <Link className="text-link" to={`/keys?key=${key.id}`}>key</Link>. Both hold.</p>
          )}
          load={signal => orNull(client.keys.limits.get(keyId, signal))}
          save={b => client.keys.limits.set(keyId, b)}
          remove={() => client.keys.limits.delete(keyId)}
          resetSpend={() => client.keys.limits.resetSpend(keyId)}
        />
      )}
    </div>
  );
}
