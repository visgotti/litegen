import { useRef } from 'react';
import { Link } from 'react-router-dom';
import type { OrgCapView } from '@litegen/sdk';
import ErrorBanner from '../../components/ErrorBanner';
import Field from '../../components/Field';
import FilterBar from '../../components/FilterBar';
import LimitsEditor, { BudgetMeter } from '../../components/LimitsEditor';
import Nothing from '../../components/Nothing';
import Pager from '../../components/Pager';
import SidePanel from '../../components/SidePanel';
import Table from '../../components/Table';
import Total from '../../components/Total';
import When from '../../components/When';
import { useConfirm } from '../../components/confirm';
import { orNull } from '../../components/limits';
import { useTenant } from '../../context/tenant';
import { useAction } from '../../hooks/useAction';
import { useAlerts } from '../../hooks/useAlerts';
import { useInAddress } from '../../hooks/useInAddress';
import { useListFilters } from '../../hooks/useListFilters';
import { useLoad } from '../../hooks/useLoad';
import { useModels } from '../../hooks/useModels';
import { shareText } from '../../numbers';
import { queryOf } from '../../query';
import { readSpend } from '../../reads';
import { client } from '../../sdk-client';
import { isoDay } from '../spend-data';

/** What each organization used lately and may use of this gateway, and whether it may go on. Its people see its limits and can't change them. */
export default function OrganizationsTab() {
  const list = useListFilters(['q']);
  const { applied: { q }, page } = list;
  const orgs = useLoad(JSON.stringify([q, page]), signal => client.admin.orgLimits.listPage({ q: q || undefined, page, perPage: 50 }, signal));
  // The open one is in the address, so that Back closes it. A link may name one that is on another page.
  const { get, go } = useInAddress();
  const asked = get('org');
  const listed = orgs.data?.data.find(o => o.org_id === asked);
  const named = useLoad(asked && orgs.data && !listed ? asked : null, async signal => (await client.admin.orgLimits.listPage({ q: asked, perPage: 1 }, signal)).data.at(0));
  const open = asked ? listed ?? named.data : undefined;
  const models = useModels(true);
  const alerts = useAlerts();
  // The thirty days that Spend opens on, where each figure leads. Spend says why the log has fewer requests, too, where applications were deleted.
  const lately = useLoad('lately', signal => readSpend({ group_by: 'org', from: isoDay(29), to: isoDay(0) }, signal));
  const change = useAction();
  const confirm = useConfirm();
  const why = useRef('');
  // Nobody suspends the organization they act in: on a single-tenant gateway, the one it runs on.
  const { who } = useTenant();

  const suspend = async (o: OrgCapView) => {
    why.current = '';
    const body = (
      <>
        <p>Its people and API keys are refused everything that makes or changes something, until you let it go on. They still read and download what they have.</p>
        <Field label="Why (its people read this)">
          <input className="input" data-testid="org-suspend-reason" data-autofocus onChange={e => { why.current = e.target.value; }} />
        </Field>
      </>
    );
    if (!(await confirm({ title: `Suspend ${o.name}?`, body, action: 'Suspend' }))) return;
    const reason = why.current.trim() || undefined;
    if (await change.run(() => client.admin.orgs.suspend(o.org_id, { reason }), { done: `${o.name} suspended` })) orgs.reload();
  };
  const resume = async (o: OrgCapView) => {
    if (await change.run(() => client.admin.orgs.resume(o.org_id), { done: `${o.name} goes on` })) orgs.reload();
  };
  const used = (o: OrgCapView) => {
    if (!lately.data) return lately.loading ? '…' : '—';
    const row = lately.data.data.find(r => r.group === o.org_id);
    if (!row) return lately.data.truncated ? '—' : <span className="muted">nothing</span>;
    const of = (status?: string) => `/spend?${queryOf({ org_id: o.org_id, status, group: 'day' })}`;
    return (
      <>
        <Link to={of()}><Total usd={row.cost_usd} /></Link>
        <div className="small muted">
          <Link to={of()}>{row.requests.toLocaleString()} request{row.requests === 1 ? '' : 's'}</Link>
          {row.failed_requests > 0 && <>, <Link to={of('failed')}>{row.failed_requests.toLocaleString()} failed</Link> ({shareText(row.failed_requests, row.requests)})</>}
        </div>
      </>
    );
  };

  return (
    <>
      <p className="hint">
        What each organization used in the last 30 days, and may use here, whatever limits it has set itself: only you can change these. A budget
        counts what it runs on this gateway’s provider keys, not on its own. The default for the ones without limits is
        under Settings; the organization a single-tenant gateway runs on has none.
      </p>
      <ErrorBanner error={change.error} testid="gateway-org-change-error" />
      <FilterBar testid="gateway-orgs" list={list} filters={[{ name: 'q', label: 'Organization', placeholder: 'its name or id' }]} />
      <ErrorBanner error={lately.error} testid="gateway-orgs-used-error" onRetry={lately.reload} />
      {orgs.loading && <div className="loading">Loading…</div>}
      <ErrorBanner intoView={!orgs.data} error={orgs.error} testid="gateway-orgs-error" onRetry={orgs.reload} />
      {orgs.data && (
        <Table stacks rows={orgs.data.data} idOf={o => o.org_id} rowTestid={o => `gateway-org-${o.org_id}`} busy={orgs.pending} emptyTestid="gateway-orgs-empty"
          empty={<Nothing of="organizations" list={list}>One is made by whoever signs up.</Nothing>}
          columns={[
            {
              head: 'Organization',
              share: 24,
              cell: o => (
                <>
                  <span title={o.name}>{o.name}</span>
                  <span className="muted small" title={o.org_id}><code>{o.org_id}</code></span>
                  {o.suspended && (
                    <span className="small" title={o.suspended.reason ?? undefined}>
                      <span className="badge unhealthy" data-testid="gateway-org-suspended">suspended</span> <When at={o.suspended.at} as="day" />{o.suspended.reason && `: ${o.suspended.reason}`}
                    </span>
                  )}
                </>
              ),
            },
            { head: 'Last 30 days', className: 'nowrap', cell: used },
            {
              head: 'Budget',
              cell: ({ limits }) => (!limits ? <span className="muted">no limit</span> : limits.max_budget_usd !== 0 ? <div className="budget-cell"><BudgetMeter limits={limits} /></div> : (
                <>
                  only its own provider keys
                  {limits.follows_default && <div className="muted small">the default</div>}
                </>
              )),
            },
            { head: 'Requests / minute', wideOnly: true, cell: o => o.limits?.rpm_limit?.toLocaleString() ?? '—' },
            { head: 'Requests at once', wideOnly: true, cell: o => o.limits?.max_parallel_requests?.toLocaleString() ?? '—' },
            { head: 'Models', wideOnly: true, cell: o => o.limits?.allowed_models?.length ?? 'all' },
            {
              head: 'Actions',
              acts: true,
              cell: o => (
                <span className="row-actions">
                  <button type="button" className="btn btn-small" data-testid={`gateway-org-edit-${o.org_id}`} aria-label={`Limits of ${o.name} (${o.org_id})`} onClick={() => go({ org: o.org_id })}>Limits</button>
                  {o.suspended && <button type="button" className="btn btn-small" disabled={change.busy} data-testid={`gateway-org-resume-${o.org_id}`} aria-label={`Let ${o.name} (${o.org_id}) go on`} onClick={() => void resume(o)}>Resume</button>}
                  {!o.suspended && o.org_id !== who?.org?.id && (
                    <button type="button" className="btn btn-danger btn-small" disabled={change.busy} data-testid={`gateway-org-suspend-${o.org_id}`} aria-label={`Suspend ${o.name} (${o.org_id})`} onClick={() => void suspend(o)}>Suspend</button>
                  )}
                </span>
              ),
            },
          ]} />
      )}
      {orgs.data && <Pager testid="gateway-orgs" page={page} pages={orgs.data.total_pages} total={`${orgs.data.total.toLocaleString()} organizations`} onPage={list.goTo} />}
      {open && (
        <SidePanel title={open.name} testid="gateway-org-panel" closeTestid="gateway-org-close" onClose={() => go({ org: '' })}>
          <div className="side-panel-content">
            <p className="hint"><code>{open.org_id}</code></p>
            <LimitsEditor
              testid="org-cap" of={open.org_id} title={`Limits of ${open.name}`} models={models} alerts={alerts} onChange={orgs.reload}
              afterwards="The gateway’s default, where one holds for it, applies from then on."
              load={signal => orNull(client.admin.orgLimits.get(open.org_id, signal))}
              save={b => client.admin.orgLimits.set(open.org_id, b)}
              remove={() => client.admin.orgLimits.delete(open.org_id)}
              resetSpend={() => client.admin.orgLimits.resetSpend(open.org_id)}
            />
          </div>
        </SidePanel>
      )}
    </>
  );
}
