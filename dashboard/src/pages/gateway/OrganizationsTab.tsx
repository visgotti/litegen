import { useRef, useState } from 'react';
import { Link } from 'react-router-dom';
import type { OrgCapView } from '@litegen/sdk';
import ErrorBanner from '../../components/ErrorBanner';
import Field from '../../components/Field';
import LimitsEditor, { BudgetMeter } from '../../components/LimitsEditor';
import Pager from '../../components/Pager';
import SidePanel from '../../components/SidePanel';
import Table from '../../components/Table';
import Total from '../../components/Total';
import { useConfirm } from '../../components/confirm';
import { orNull } from '../../components/limits';
import { useTenant } from '../../context/tenant';
import { dayText } from '../../dates';
import { useAction } from '../../hooks/useAction';
import { useLoad } from '../../hooks/useLoad';
import { shareText } from '../../numbers';
import { queryOf } from '../../query';
import { readSpend } from '../../reads';
import { client } from '../../sdk-client';
import { isoDay } from '../spend-data';

/** An organization as the operator's list has it. `suspended`: since when it only reads what it has, and why. */
type Listed = OrgCapView & { suspended?: { at: string; reason?: string | null } | null };

/** What each organization used lately and may use of this gateway, and whether it may go on. Its people see its limits and can't change them. */
export default function OrganizationsTab() {
  const [page, setPage] = useState(1);
  const [open, setOpen] = useState<Listed | null>(null);
  const orgs = useLoad(`org-limits:${page}`, signal => client.admin.orgLimits.listPage({ page, perPage: 50 }, signal));
  const models = useLoad('models', signal => client.models.list({ all: true }, signal));
  // The thirty days that Spend opens on.
  const lately = useLoad('lately', signal => readSpend({ group_by: 'org', from: isoDay(29), to: isoDay(0) }, signal));
  const change = useAction();
  const confirm = useConfirm();
  const why = useRef('');
  // Nobody suspends the organization they act in: on a single-tenant gateway, the one it runs on.
  const { who } = useTenant();

  const suspend = async (o: Listed) => {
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
  const resume = async (o: Listed) => {
    if (await change.run(() => client.admin.orgs.resume(o.org_id), { done: `${o.name} goes on` })) orgs.reload();
  };
  const used = (o: Listed) => {
    if (!lately.data) return lately.loading ? '…' : '—';
    const row = lately.data.data.find(r => r.group === o.org_id);
    if (!row) return lately.data.truncated ? '—' : <span className="mg-muted">nothing</span>;
    const of = (status?: string) => `/logs?${queryOf({ org_id: o.org_id, status })}`;
    return (
      <>
        <Link className="text-link" to={`/spend?${queryOf({ org_id: o.org_id, group: 'day' })}`}><Total usd={row.cost_usd} /></Link>
        <div className="mg-small mg-muted">
          <Link className="text-link" to={of()}>{row.requests.toLocaleString()} request{row.requests === 1 ? '' : 's'}</Link>
          {row.failed_requests > 0 && <>, <Link className="text-link" to={of('failed')}>{row.failed_requests.toLocaleString()} failed</Link> ({shareText(row.failed_requests, row.requests)})</>}
        </div>
      </>
    );
  };

  return (
    <div className="mg-card">
      <div className="mg-card-head"><h3 id="organizations">Organizations</h3></div>
      <p className="mg-hint">
        What each used in the last 30 days, and may use here, whatever limits it has set itself: only you can change these. A budget
        counts what an organization runs on this gateway&apos;s vendor keys, not on its own. The default for the ones without limits is
        under Settings; the organization a single-tenant gateway runs on has none.
      </p>
      <ErrorBanner error={change.error} testid="gateway-org-change-error" />
      <ErrorBanner error={lately.error} testid="gateway-orgs-used-error" onRetry={lately.reload} />
      {orgs.loading && <div className="mg-muted">Loading…</div>}
      <ErrorBanner intoView={!orgs.data} error={orgs.error} testid="gateway-orgs-error" onRetry={orgs.reload} />
      {orgs.data?.data.length === 0 && <div className="mg-muted" data-testid="gateway-orgs-empty">{page > 1 ? 'No organizations on this page.' : 'No organizations yet.'}</div>}
      {orgs.data && orgs.data.data.length > 0 && (
        <Table<Listed> rows={orgs.data.data} idOf={o => o.org_id} rowTestid={o => `gateway-org-${o.org_id}`} busy={orgs.pending} empty=""
          columns={[
            {
              head: 'Organization',
              share: 60,
              cell: o => (
                <>
                  <span title={o.name}>{o.name}</span>
                  <span className="mg-muted mg-small mg-mono" title={o.org_id}>{o.org_id}</span>
                  {o.suspended && (
                    <span className="mg-small" title={o.suspended.reason ?? undefined}>
                      <span className="badge unhealthy" data-testid="gateway-org-suspended">suspended</span> {dayText(o.suspended.at)}{o.suspended.reason && `: ${o.suspended.reason}`}
                    </span>
                  )}
                </>
              ),
            },
            { head: 'Last 30 days', className: 'nowrap', cell: used },
            {
              head: 'Budget',
              cell: o => (
                <div style={{ minWidth: 180 }}>
                  {!o.limits ? <span className="mg-muted">no limit</span> : o.limits.max_budget_usd === 0 ? 'only its own vendor keys' : <BudgetMeter limits={o.limits} />}
                  {o.limits?.follows_default && o.limits.max_budget_usd === 0 && <div className="mg-muted mg-small">the default</div>}
                </div>
              ),
            },
            { head: 'RPM', wideOnly: true, cell: o => o.limits?.rpm_limit?.toLocaleString() ?? '—' },
            { head: 'Parallel', wideOnly: true, cell: o => o.limits?.max_parallel_requests?.toLocaleString() ?? '—' },
            { head: 'Models', wideOnly: true, cell: o => o.limits?.allowed_models?.length ?? 'all' },
            {
              head: 'Actions',
              className: 'nowrap',
              cell: o => (
                <span className="row-actions" style={{ flexWrap: 'nowrap' }}>
                  <button type="button" className="btn btn-secondary btn-small" data-testid={`gateway-org-edit-${o.org_id}`} aria-label={`Limits of ${o.name} (${o.org_id})`} onClick={() => setOpen(o)}>Limits</button>
                  {o.suspended && <button type="button" className="btn btn-secondary btn-small" disabled={change.busy} data-testid={`gateway-org-resume-${o.org_id}`} aria-label={`Let ${o.name} (${o.org_id}) go on`} onClick={() => void resume(o)}>Resume</button>}
                  {!o.suspended && o.org_id !== who?.org?.id && (
                    <button type="button" className="btn btn-danger btn-small" disabled={change.busy} data-testid={`gateway-org-suspend-${o.org_id}`} aria-label={`Suspend ${o.name} (${o.org_id})`} onClick={() => void suspend(o)}>Suspend</button>
                  )}
                </span>
              ),
            },
          ]} />
      )}
      {orgs.data && <Pager testid="gateway-orgs" page={page} pages={orgs.data.total_pages} total={`${orgs.data.total.toLocaleString()} organizations`} onPage={setPage} />}
      {open && (
        <SidePanel title={open.name} testid="gateway-org-panel" closeTestid="gateway-org-close" onClose={() => setOpen(null)}>
          <div className="side-panel-content">
            <p className="mg-mono mg-muted">{open.org_id}</p>
            <LimitsEditor
              testid="org-cap" of={open.org_id} title={`Limits of ${open.name}`} models={models} onChange={orgs.reload}
              afterwards="The gateway's default, where one holds for it, applies from then on."
              load={signal => orNull(client.admin.orgLimits.get(open.org_id, signal))}
              save={b => client.admin.orgLimits.set(open.org_id, b)}
              remove={() => client.admin.orgLimits.delete(open.org_id)}
              resetSpend={() => client.admin.orgLimits.resetSpend(open.org_id)}
            />
          </div>
        </SidePanel>
      )}
    </div>
  );
}
