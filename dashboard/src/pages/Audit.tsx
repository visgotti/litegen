import { useState } from 'react';
import { Link } from 'react-router-dom';
import CopyButton from '../components/CopyButton';
import ErrorBanner from '../components/ErrorBanner';
import FilterBar from '../components/FilterBar';
import ListHead from '../components/ListHead';
import Pager from '../components/Pager';
import Table from '../components/Table';
import When from '../components/When';
import { keyChoices } from '../components/requests';
import { useCan } from '../components/useCan';
import { useTenant } from '../context/tenant';
import { rangeEnd, rangeStart } from '../dates';
import { useListFilters } from '../hooks/useListFilters';
import { useLoad } from '../hooks/useLoad';
import { useOrgs } from '../hooks/useOrgs';
import { queryOf } from '../query';
import { exportCsv, readAudit, type AuditEntry } from '../reads';
import { client } from '../sdk-client';
import { NOBODYS, actorOf, changesOf, doneBy, pageOf, targetId, targetName } from './audit-data';

const PER_PAGE = 50;

/** What an entry kept of its target, laid out; as it came when it is not JSON. */
function pretty(kept: string): string {
  try {
    return JSON.stringify(JSON.parse(kept), null, 2);
  } catch {
    return kept;
  }
}

/** Who changed what, and when: the organization's, or for a hosted gateway's operator the gateway's own, or any one organization's. */
export default function Audit() {
  const can = useCan();
  const { activeOrg, apps, who } = useTenant();
  const orgs = useOrgs();
  const list = useListFilters(['org_id', 'actor', 'action', 'target_id', 'from', 'to']);
  const asked = { ...list.applied, from: rangeStart(list.applied.from), to: rangeEnd(list.applied.to) };
  const audit = useLoad(JSON.stringify([asked, list.page]), signal => readAudit({ ...asked, page: list.page, per_page: PER_PAGE }, signal));
  const people = useLoad(activeOrg && can('member:read') ? 'people' : null, signal => client.orgs.members.list(activeOrg!, signal));
  const keys = useLoad(!orgs.operator && can('key:read:any') ? 'keys' : null, signal => client.keys.list(signal));
  const [open, setOpen] = useState<ReadonlySet<string>>(new Set());

  const toggle = (id: string) => setOpen(shown => {
    const next = new Set(shown);
    if (!next.delete(id)) next.add(id);
    return next;
  });
  const rows = audit.data?.data ?? [];
  const byKey = keyChoices(keys.data ?? []).map(c => ({ ...c, group: 'API keys' }));
  const members = people.data ?? [];
  const byPerson = members.map(m => ({ value: m.user_id, label: m.email, group: 'People' }));
  const names = Object.fromEntries([
    ...members.map(m => [m.user_id, m.email]), ...(keys.data ?? []).map(k => [k.id, k.name]), ...apps.map(a => [a.id, a.name]),
    ...orgs.choices.map(o => [o.value, o.label]), ...(who?.org?.name ? [[who.org.id, who.org.name]] : []),
  ]);

  return (
    <div>
      <ListHead title="Audit Log" testid="audit" onRefresh={audit.reload} csv={() => exportCsv('audit', asked)} />
      <FilterBar testid="audit" list={list} filters={[
        orgs.operator && { name: 'org_id', label: 'Organization', choices: orgs.choices, placeholder: 'the gateway’s own' },
        { name: 'actor', label: 'Who', choices: [...Object.entries(NOBODYS).map(([value, label]) => ({ value, label })), ...byPerson, ...byKey] },
        // Any action can be typed; the ones on this page are suggested.
        { name: 'action', label: 'Action', placeholder: 'e.g. key.create', suggested: [...new Set(rows.map(e => e.action))].sort() },
        {
          name: 'target_id', label: 'Done to',
          choices: [...byPerson, ...byKey, ...apps.map(a => ({ value: a.id, label: a.name, group: 'Applications' }))],
        },
        { name: 'from', label: 'From', when: true },
        { name: 'to', label: 'To', when: true },
      ]} />

      <ErrorBanner error={orgs.error} testid="audit-orgs-error" onRetry={orgs.reload} />
      <ErrorBanner error={people.error || keys.error} testid="audit-names-error" onRetry={() => { people.reload(); keys.reload(); }} />
      <ErrorBanner error={audit.error} testid="audit-error" onRetry={audit.reload} />
      {audit.loading && <div className="loading">Loading audit log…</div>}
      {audit.data && (
        <>
          <Table testid="audit-table" rows={rows} idOf={e => e.id} rowTestid={e => `audit-row-${e.id}`} busy={audit.pending}
            empty={`No audit log entries${Object.values(list.applied).some(Boolean) ? ' match these filters' : ''}`}
            opens={{ onPress: e => toggle(e.id), expanded: e => open.has(e.id), label: e => `Details of ${e.action}, ${new Date(e.created_at).toLocaleString()}` }}
            columns={[
              { head: 'Time', cell: e => <When at={e.created_at} /> },
              { head: 'Who', share: 22, cell: e => <span title={doneBy(e, names)}>{doneBy(e, names)}</span> },
              { head: 'Action', className: 'nowrap', cell: e => <code>{e.action}</code> },
              {
                head: 'Done to',
                share: 28,
                cell: e => <><span title={targetName(e, names)}>{targetName(e, names)}</span><span className="mg-muted mg-small">{e.target_type.replaceAll('_', ' ')}</span></>,
              },
              { head: 'What changed', share: 50, cell: e => <span className="mg-muted" title={changesOf(e)}>{changesOf(e) || '—'}</span> },
            ]}
            detail={e => <div data-testid={`audit-detail-${e.id}`}><Entry row={e} names={names} orgId={list.applied.org_id} /></div>} />
          <Pager testid="audit" page={list.page} pages={audit.data.total_pages} total={`${audit.data.total.toLocaleString()} entries`} onPage={list.goTo} />
        </>
      )}
    </div>
  );
}

/** One entry, all of it: what its row in the list leaves out is read with it. */
function Entry({ row, names, orgId }: { row: AuditEntry; names: Readonly<Record<string, string>>; orgId: string }) {
  const { who } = useTenant();
  const whole = useLoad(row.left_out?.length ? 'whole' : null, signal => client.audit.get(row.id, { org_id: row.org_id ?? undefined }, signal));
  const e: AuditEntry = whole.data ?? row;
  // Whose address or key it is, where the entry's own word for them is another.
  const person = e.actor_user_id && names[e.actor_user_id];
  // The operator reads another organization's log, and opens none of its pages.
  const page = who?.kind === 'key' && !who.org ? null : pageOf(e);
  const all = (asked: Record<string, string>) => `/audit?${queryOf({ org_id: orgId, ...asked })}`;
  return (
    <>
      <dl className="facts">
        <dt>Who</dt>
        <dd>
          {doneBy(e, names)}
          {person && person !== doneBy(e, names) && <span className="mg-muted">{e.actor_key_id ? `, a key of ${person}` : `, now ${person}`}</span>}
          {e.actor_key_id && <span className="mg-muted mg-mono"> {e.actor_key_id}</span>}{' '}
          <Link className="text-link mg-small" data-testid="audit-same-actor" to={all({ actor: actorOf(e) })}>everything they did</Link>
        </dd>
        <dt>Done to</dt>
        <dd>
          {page ? <Link className="text-link" to={page}>{targetName(e, names)}</Link> : targetName(e, names)}
          <span className="mg-muted"> {e.target_type.replaceAll('_', ' ')}</span>{' '}
          <Link className="text-link mg-small" data-testid="audit-same-target" to={all({ target_id: e.target_id })}>everything done to it</Link>
        </dd>
        <dt>Its id</dt>
        <dd className="row-actions"><span className="mg-mono">{targetId(e)}</span><CopyButton small text={targetId(e)} what="the id" /></dd>
        {e.org_id && <><dt>Organization</dt><dd>{names[e.org_id] ?? <span className="mg-mono">{e.org_id}</span>}</dd></>}
        <dt>Entry</dt>
        <dd className="mg-mono">{e.id}</dd>
      </dl>
      <ErrorBanner error={whole.error} testid={`audit-entry-error-${e.id}`} onRetry={whole.reload} />
      {whole.loading && <div className="mg-muted">Loading what it changed…</div>}
      {e.before_json && <><strong>Before</strong><pre className="code-box">{pretty(e.before_json)}</pre></>}
      {e.after_json && <><strong>After</strong><pre className="code-box">{pretty(e.after_json)}</pre></>}
    </>
  );
}
