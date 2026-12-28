import { useRef, useState, type RefObject } from 'react';
import { Link, useNavigate, useSearchParams } from 'react-router-dom';
import type { EntityLimits } from '@litegen/sdk';
import Card from '../components/Card';
import ErrorBanner from '../components/ErrorBanner';
import LimitsEditor, { BudgetMeter } from '../components/LimitsEditor';
import PageHead from '../components/PageHead';
import Pager from '../components/Pager';
import Table from '../components/Table';
import { entityLabel, heldTo, orNull } from '../components/limits';
import { keyChoices, shortId } from '../components/requests';
import { useCan } from '../components/useCan';
import { useTenant } from '../context/tenant';
import { useAlerts } from '../hooks/useAlerts';
import { useLoad } from '../hooks/useLoad';
import { useModels } from '../hooks/useModels';
import { readOrgCap } from '../org-cap';
import { queryOf } from '../query';
import { clientHere } from '../sdk-client';
import { ownLimits } from './key-quota';

const TYPE_LABEL: Record<string, string> = {
  org: 'organization',
  app: 'application',
  member: 'member',
  key: 'API key',
  end_user: 'end user',
  org_cap: 'this gateway',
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
  const limits: EntityLimits[] = rows.data?.data ?? [];
  const cap = useLoad('org-cap', readOrgCap);
  // Every model served: the allowlist here is what hides the others elsewhere.
  const models = useModels(true);
  const alerts = useAlerts();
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
  const idOf = (r: EntityLimits) => (r.entity_type === 'member' || r.entity_type === 'end_user' ? r.entity_id.slice(r.entity_id.indexOf(':') + 1) : r.entity_id);
  const intoView = (form: RefObject<HTMLDivElement | null>) => form.current?.scrollIntoView({ block: 'nearest' });
  /** What a press on a row leads to: the form of whom it holds. The gateway's own row, and another application's, have none here. */
  const formOf = (r: EntityLimits): (() => void) | undefined => ({
    org: () => intoView(orgForm),
    app: r.entity_id === activeApp ? () => intoView(appForm) : undefined,
    member: activeOrg ? () => pick('member', idOf(r)) : undefined,
    // One whose name the reader isn't told is somebody else's, and so is its form.
    key: can('key:read:any') || r.entity_name ? () => pick('key', r.entity_id) : undefined,
    end_user: () => void navigate(`/end-users?${queryOf({ id: idOf(r) })}`),
    org_cap: undefined,
  })[r.entity_type];

  const memberName = members.data?.find(m => m.user_id === memberId)?.email ?? (memberId ? shortId(memberId) : '');
  const keyName = key?.name ?? limits.find(r => r.entity_type === 'key' && r.entity_id === keyId)?.entity_name ?? (keyId ? shortId(keyId) : '');
  const held = (keys.data ?? []).filter(k => k.status !== 'revoked' && ownLimits(k)).length;

  return (
    <div>
      <PageHead about="What may be spent, how often one may ask, and which models may be used. A request is held to the limits of its key, its member, its application and the organization: the strictest wins." />

      {!rows.error && <ErrorBanner error={cap.error} testid="org-cap-error" onRetry={cap.reload} />}
      {cap.data && (
        <Card title="What this gateway lets your organization use" testid="org-cap" about="Set by whoever runs this gateway: only they can change it. The budget counts what runs on the gateway’s provider keys. What runs on a key of your own (Providers) costs nothing of it.">
          {cap.data.max_budget_usd === 0
            ? <p className="hint" data-testid="org-cap-closed">The gateway’s provider keys are closed to your organization. It can use the providers it has a key of its own for, stored under Providers.</p>
            : <BudgetMeter limits={cap.data} testid="org-cap-meter" />}
          {heldTo(cap.data) && <p className="hint" data-testid="org-cap-rest">{heldTo(cap.data)}</p>}
        </Card>
      )}

      <Card title="All limits in this organization" testid="limits-overview">
        <ErrorBanner intoView={!rows.data} error={rows.error} testid="limits-error" onRetry={() => { rows.reload(); cap.reload(); }} />
        {rows.loading && <div className="muted">Loading…</div>}
        {rows.data && (
          <Table rows={limits} idOf={r => `${r.entity_type}:${r.entity_id}`} rowTestid={r => `limits-row-${r.entity_type}`} busy={rows.pending} emptyTestid="limits-empty"
            empty={page > 1 ? 'No limits on this page.' : 'No limits yet: whoever may generate can spend without end. Set the first below.'}
            opens={{ onPress: r => formOf(r)?.(), only: r => formOf(r) !== undefined, label: r => `Change the limits of ${r.entity_name ?? idOf(r)}` }}
            columns={[
              { head: 'Who', share: 34, cell: r => <><span title={entityLabel(r)}>{entityLabel(r)}</span><span className="muted small">{TYPE_LABEL[r.entity_type] ?? r.entity_type}</span></> },
              {
                head: 'Budget',
                cell: r => {
                  const own = r.entity_type === 'key' && keys.data?.find(k => k.id === r.entity_id);
                  return <div className="budget-cell"><BudgetMeter limits={r} />{own && ownLimits(own) && <div className="muted small">By itself: {ownLimits(own)}.</div>}</div>;
                },
              },
              { head: 'Requests / minute', phone: false, cell: r => r.rpm_limit?.toLocaleString() ?? '—' },
              { head: 'Requests at once', phone: false, cell: r => r.max_parallel_requests?.toLocaleString() ?? '—' },
              { head: 'Models', phone: false, cell: r => r.allowed_models?.length ?? 'all' },
            ]} />
        )}
        {held > 0 && (
          <p className="hint">
            {held === 1 ? '1 API key has a quota or a rate of its own' : `${held} API keys have quotas or rates of their own`}, set under <Link to="/keys">API keys</Link>. That holds as well.
          </p>
        )}
        {rows.data && <Pager testid="limits" page={page} pages={rows.data.total_pages} onPage={setPage} />}
      </Card>

      {activeOrg ? (
        <>
          <div ref={orgForm}>
            <LimitsEditor
              testid="org-limits" of={activeOrg} title="Budget of the organization" models={models} alerts={alerts} readOnly={!can('org:write')} onChange={rows.reload}
              load={signal => orNull(client.orgs.limits.get(activeOrg, signal))}
              save={b => client.orgs.limits.set(activeOrg, b)}
              remove={() => client.orgs.limits.delete(activeOrg)}
              resetSpend={() => client.orgs.limits.resetSpend(activeOrg)}
            />
          </div>
          {activeApp && (
            <div ref={appForm}>
              <LimitsEditor
                testid="app-limits" of={activeApp} title={`Budget of the application ${apps.find(a => a.id === activeApp)?.name ?? shortId(activeApp)}`} models={models} alerts={alerts} readOnly={!can('app:write')} onChange={rows.reload}
                load={signal => orNull(client.apps.limits.get(activeApp, signal))}
                save={b => client.apps.limits.set(activeApp, b)}
                remove={() => client.apps.limits.delete(activeApp)}
                resetSpend={() => client.apps.limits.resetSpend(activeApp)}
              />
            </div>
          )}
          <ErrorBanner error={members.error} testid="budget-members-error" onRetry={members.reload} />
          {memberId && (
            <LimitsEditor
              testid="member-limits" of={memberId} title={`Budget of the member ${memberName}`} models={models} alerts={alerts}
              whose={(members.data?.length ?? 0) < 2 ? undefined : { over: 'Budget of a member', choice: (
                <select className="input" aria-label="Member" value={memberId} data-testid="member-select" onChange={e => pick('member', e.target.value)}>
                  {members.data!.map(m => <option key={m.user_id} value={m.user_id}>{m.email} ({m.role})</option>)}
                </select>
              ) }} readOnly={!can('member:write')} onChange={rows.reload} ledTo={askedMember !== ''}
              load={signal => orNull(client.orgs.memberLimits.get(activeOrg, memberId, signal))}
              save={b => client.orgs.memberLimits.set(activeOrg, memberId, b)}
              remove={() => client.orgs.memberLimits.delete(activeOrg, memberId)}
              resetSpend={() => client.orgs.memberLimits.resetSpend(activeOrg, memberId)}
            />
          )}
        </>
      ) : (
        <p className="notice" data-testid="budgets-keys-only">
          {canKeys ? 'Signed in with an API key, you can set the budgets of keys here. The organization’s' : 'Signed in with an API key, you read the budgets here. The organization’s'}, its
          applications’ and its members’ are set by an owner or admin signed in with an account.
        </p>
      )}

      <ErrorBanner error={keys.error} testid="budget-keys-error" onRetry={keys.reload} />
      {keyId && (
        <LimitsEditor
          testid="key-limits" of={keyId} title={`Budget of the API key ${keyName}`} models={models} alerts={alerts}
          whose={choices.length < 2 ? undefined : { over: 'Budget of an API key', choice: (
            <select className="input" aria-label="API key" value={keyId} data-testid="key-select" onChange={e => pick('key', e.target.value)}>
              {choices.map(c => <option key={c.value} value={c.value}>{c.label}</option>)}
              {askedKey && !choices.some(c => c.value === askedKey) && <option value={askedKey}>{keyName}</option>}
            </select>
          ) }} readOnly={!canKeys} onChange={rows.reload} ledTo={askedKey !== ''}
          besides={key && ownLimits(key) && (
            <p className="hint" data-testid="key-own-limits">By itself: {ownLimits(key)}, set on the <Link to={`/keys?key=${key.id}`}>key</Link>. Both hold.</p>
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
