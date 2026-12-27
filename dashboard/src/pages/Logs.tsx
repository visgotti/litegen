import { useSearchParams } from 'react-router-dom';
import ErrorBanner from '../components/ErrorBanner';
import FilterBar from '../components/FilterBar';
import ListHead from '../components/ListHead';
import OwnOnly from '../components/OwnOnly';
import Pager from '../components/Pager';
import RequestTable from '../components/RequestTable';
import TracePanel from '../components/TracePanel';
import { MEDIA, STATUSES, keyChoices, shortId } from '../components/requests';
import { useCan } from '../components/useCan';
import { useTenant } from '../context/tenant';
import { rangeEnd, rangeStart } from '../dates';
import { useListFilters } from '../hooks/useListFilters';
import { useLive } from '../hooks/useLive';
import { useLoad } from '../hooks/useLoad';
import { useOrgs } from '../hooks/useOrgs';
import { useUsed } from '../hooks/useUsed';
import { exportCsv, readLogs, readSpendLog, type RequestRow } from '../reads';
import { client } from '../sdk-client';

const PER_PAGE = 25;

/**
 * Every request the application's callers made, newest first: whose it was, what became of it, and each in full. For
 * whoever runs a hosted gateway, every organization's, without what was asked for.
 */
export default function Logs() {
  const can = useCan();
  const { activeOrg } = useTenant();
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
  const everybodys = orgs.operator || can('key:read:any');
  const used = useUsed(orgs.operator);
  const mayKeys = !orgs.operator && (everybodys || can('key:read:own'));
  const mayPeople = activeOrg !== null && everybodys && can('member:read');
  const keys = useLoad(mayKeys ? 'keys' : null, signal => client.keys.list(signal));
  const people = useLoad(mayPeople ? 'people' : null, signal => client.orgs.members.list(activeOrg!, signal));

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
  // Out of a link, a key or a person may be none of those one can choose: the requests found say who it is.
  const { key_id, user_id } = list.applied;
  const withOf = (choices: { value: string; label: string }[], id: string, name: string | null | undefined) => (
    id && !choices.some(c => c.value === id) ? [...choices, { value: id, label: name ?? shortId(id) }] : choices);
  const byKey = (mayKeys || key_id !== '') && withOf(keyChoices(keys.data ?? []), key_id, rows[0]?.key_name);
  const byPerson = (mayPeople || user_id !== '') && withOf((people.data ?? []).map(m => ({ value: m.user_id, label: m.email })), user_id, rows[0]?.user_email);

  return (
    <div>
      <ListHead title="Request Logs" testid="logs" live={live} onRefresh={logs.reload} csv={orgs.operator && !asked.org_id ? undefined : () => exportCsv('logs', asked)} />
      <FilterBar testid="logs" list={list} filters={[
        orgs.operator && { name: 'org_id', label: 'Organization', choices: orgs.choices },
        { name: 'status', label: 'Status', choices: STATUSES },
        byKey && { name: 'key_id', label: 'API key', choices: byKey },
        byPerson && { name: 'user_id', label: 'Person', choices: byPerson },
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
      <ErrorBanner error={keys.error || people.error || orgs.error} testid="logs-names-error" onRetry={() => { keys.reload(); people.reload(); orgs.reload(); }} />
      <ErrorBanner error={logs.error} testid="logs-error" onRetry={logs.reload} />
      {logs.loading && <div className="loading">Loading logs…</div>}
      {logs.data && (
        <>
          <RequestTable testid="logs" rows={rows} busy={logs.pending} onOpen={r => show(r.id)} place={orgs.place}
            empty={Object.values(list.applied).some(Boolean) ? 'No request matches these filters.' : 'No logs yet'} />
          <Pager testid="logs" page={list.page} pages={logs.data.pages} total={`${logs.data.total.toLocaleString()} requests`} onPage={list.goTo} />
        </>
      )}
      {open && <TracePanel key={open} id={open} row={rows.find(l => l.id === open)} onClose={() => show(null)} />}
    </div>
  );
}
