import { Link, useSearchParams } from 'react-router-dom';
import ErrorBanner from '../components/ErrorBanner';
import FilterBar from '../components/FilterBar';
import ListHead from '../components/ListHead';
import Nothing from '../components/Nothing';
import OwnOnly from '../components/OwnOnly';
import Pager from '../components/Pager';
import RequestTable from '../components/RequestTable';
import TracePanel from '../components/TracePanel';
import { MEDIA, STATUSES } from '../components/requests';
import { useCan } from '../components/useCan';
import { rangeEnd, rangeStart } from '../dates';
import { useListFilters } from '../hooks/useListFilters';
import { useLive } from '../hooks/useLive';
import { useLoad } from '../hooks/useLoad';
import { useMakers } from '../hooks/useMakers';
import { useOrgs } from '../hooks/useOrgs';
import { useUsed } from '../hooks/useUsed';
import { exportCsv, readLogs, readSpendLog, type RequestRow } from '../reads';

const PER_PAGE = 25;

/**
 * Every request the application's callers made, newest first: whose it was, what became of it, and each in full. For
 * whoever runs a hosted gateway, every organization's, without what was asked for.
 */
export default function Logs() {
  const can = useCan();
  const orgs = useOrgs();
  const list = useListFilters(['org_id', 'status', 'key_id', 'user_id', 'end_user', 'model', 'provider', 'media_type', 'tag', 'id', 'from', 'to']);
  const asked = { ...list.applied, from: rangeStart(list.applied.from), to: rangeEnd(list.applied.to) };
  const live = useLive('logs');
  // The request log is read in one organization, the spend log over all of them. It has the same rows, and no medium to narrow them by.
  const read = (signal: AbortSignal) => {
    const page = { page: list.page, per_page: PER_PAGE };
    return orgs.operator ? readSpendLog({ ...asked, media_type: undefined, ...page }, signal) : readLogs({ ...asked, org_id: undefined, ...page }, signal);
  };
  const logs = useLoad(JSON.stringify([asked, list.page]), async signal => {
    const { data, total, total_pages } = await read(signal);
    return { rows: data as RequestRow[], total, pages: total_pages };
  }, live.again);
  // A key that only manages reads no generation, and everybody's requests all the same.
  const everybodys = orgs.operator || can('generation:read:any') || can('key:read:any');
  const used = useUsed(orgs.operator);

  // The open request is in the address, so that it can be linked to, and Back closes it.
  const [params, setParams] = useSearchParams();
  const open = params.get('log');
  const show = (id: string | null) => setParams(now => {
    const next = new URLSearchParams(now);
    if (id) next.set('log', id);
    else next.delete('log');
    return next;
  });
  const rows = logs.data?.rows ?? [];
  const makers = useMakers(list.applied, rows[0]);

  return (
    <div>
      <ListHead testid="logs" live={live} onRefresh={logs.reload} csv={orgs.operator && !asked.org_id ? undefined : () => exportCsv('logs', asked)} />
      <FilterBar testid="logs" list={list} filters={[
        orgs.operator && { name: 'org_id', label: 'Organization', choices: orgs.choices },
        { name: 'status', label: 'Status', choices: STATUSES },
        makers.byKey,
        makers.byPerson,
        { name: 'end_user', label: 'End user' },
        { name: 'model', label: 'Model', choices: used.data?.models ?? [] },
        { name: 'provider', label: 'Provider', choices: used.data?.providers ?? [] },
        !orgs.operator && { name: 'media_type', label: 'Type', choices: MEDIA },
        { name: 'tag', label: 'Tag' },
        { name: 'id', label: 'Request id' },
        { name: 'from', label: 'From', when: true },
        { name: 'to', label: 'To', when: true },
      ]} />
      <OwnOnly all={everybodys} what="requests" />

      <ErrorBanner error={used.error} testid="logs-used-error" onRetry={used.reload} />
      <ErrorBanner error={makers.error || orgs.error} testid="logs-names-error" onRetry={() => { makers.reload(); orgs.reload(); }} />
      <ErrorBanner error={logs.error} testid="logs-error" onRetry={logs.reload} />
      {logs.loading && <div className="loading">Loading…</div>}
      {logs.data && (
        <>
          <RequestTable testid="logs" rows={rows} busy={logs.pending} onOpen={r => show(r.id)} place={orgs.place}
            empty={<Nothing of="requests" list={list}>{can('generation:create') && <><Link to="/connect">Connect</Link> shows how to send one.</>}</Nothing>} />
          <Pager testid="logs" page={list.page} pages={logs.data.pages} total={`${logs.data.total.toLocaleString()} requests`} onPage={list.goTo} />
        </>
      )}
      {open && <TracePanel key={open} id={open} row={rows.find(l => l.id === open)} onClose={() => show(null)} />}
    </div>
  );
}
