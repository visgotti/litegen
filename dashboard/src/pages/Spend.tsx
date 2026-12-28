import { useState, type ReactNode } from 'react';
import { Link } from 'react-router-dom';
import type { SpendReportRow } from '@litegen/sdk';
import Card from '../components/Card';
import ErrorBanner from '../components/ErrorBanner';
import FilterBar from '../components/FilterBar';
import ListHead from '../components/ListHead';
import OverTime from '../components/OverTime';
import Pager from '../components/Pager';
import RequestTable from '../components/RequestTable';
import Stat from '../components/Stat';
import Table from '../components/Table';
import Total from '../components/Total';
import TracePanel from '../components/TracePanel';
import { hoursOf, overTime, spanBetween, type Bar } from '../components/over-time';
import { STATUSES, shortId } from '../components/requests';
import { useTenant } from '../context/tenant';
import { useInAddress } from '../hooks/useInAddress';
import { useListFilters } from '../hooks/useListFilters';
import { useLoad } from '../hooks/useLoad';
import { useOrgs } from '../hooks/useOrgs';
import { useUsed } from '../hooks/useUsed';
import { shareText } from '../numbers';
import { queryOf } from '../query';
import { readSpend, readSpendLog } from '../reads';
import { GROUPS, filterOf, isoDay, labelOf, nextGroup, organizationOf, rangesOf, reportCsv, rowId, timesOf, wholeDays, withinDays } from './spend-data';

const PER_PAGE = 25;
/** How many groups show before one asks for all: a month of days. */
const FIRST = 31;

/** What was spent, by whatever one asks: a press on a row asks for it alone, and goes on to the next question. */
export default function Spend() {
  const { apps } = useTenant();
  // Whoever runs a hosted gateway sees what each organization uses, and starts there.
  const orgs = useOrgs();
  const groups = orgs.operator ? [{ value: 'org' as const, label: 'Organization' }, ...GROUPS] : GROUPS;
  const list = useListFilters(['from', 'to', 'org_id', 'app_id', 'key_id', 'user_id', 'end_user', 'tag', 'model', 'provider', 'status', 'group'],
    { from: isoDay(29), to: isoDay(0), group: groups[0].value });
  const { group, ...asked } = list.applied;
  const by = groups.find(g => g.value === group)?.value ?? 'day';
  const question = JSON.stringify(asked);
  const report = useLoad(`${question}:${by}`, signal => readSpend({ ...asked, group_by: by }, signal));
  const log = useLoad(`${question}:${list.page}`, signal => readSpendLog({ ...asked, page: list.page, per_page: PER_PAGE }, signal));
  const used = useUsed(true);
  // The open request is in the address, so that it can be linked to, and Back closes it.
  const { get, go } = useInAddress();
  const open = get('log');
  // Every group of this question was asked for: of another, the first few again.
  const [allOf, setAllOf] = useState('');

  // The rows answer the question before until the new answer is there: they are named by what they are.
  const shown = report.data;
  const rowsBy = groups.find(g => g.value === shown?.group_by) ?? { value: by, label: '' };
  const newestFirst = rowsBy.value === 'day' || rowsBy.value === 'hour';
  const rows = newestFirst ? [...shown?.data ?? []].sort((a, b) => (b.group ?? '').localeCompare(a.group ?? '')) : shown?.data ?? [];
  const dearest = Math.max(0, ...rows.map(r => r.cost_usd));
  const all = allOf === `${question}:${by}`;
  const failed = shown && !shown.truncated && rowsBy.value !== 'tag' ? rows.reduce((n, r) => n + r.failed_requests, 0) : undefined;

  const press = (row: SpendReportRow) => {
    const next = { ...list.applied, ...filterOf(rowsBy.value, row), ...(rowsBy.value === 'day' && withinDays(asked, row.group!, row.group!)) };
    list.apply({ ...next, group: nextGroup(rowsBy.value, next) });
  };
  const namesOf = (row: SpendReportRow) => [labelOf(rowsBy.value, row), organizationOf(row)] as const;

  // One day by its hours, and more by the day: where a day begins the report's days do, in UTC.
  const days = rows.flatMap(r => r.group ?? []).sort();
  const whole = wholeDays(asked);
  const times = timesOf(asked);
  const span = rowsBy.value === 'hour' ? (!times && asked.from !== '' && asked.from === asked.to ? hoursOf(asked.from) : null)
    : rowsBy.value === 'day' && days.length > 0 ? spanBetween(whole.from || days[0], whole.to || days.at(-1)!) : null;
  const barLeads = (bar: Bar) => {
    const next = { ...asked, ...(rowsBy.value === 'hour' ? { from: bar.from, to: bar.to } : withinDays(asked, bar.from, bar.to)) };
    return `/spend?${queryOf({ ...next, group: nextGroup(rowsBy.value, next) })}`;
  };

  // The report still counts what deleted applications asked for, and the log has none of it: how many those are, where the two differ.
  const apart = shown && log.data && !report.pending && !log.pending ? shown.total_requests - log.data.total : 0;
  const sums = useLoad(apart > 0 ? `${question}:${apart}` : null, async signal => (
    (await readSpend({ ...asked, group_by: 'app' }, signal)).data.reduce((n, r) => n + (r.deleted ? r.requests : 0), 0)));
  const gone = apart > 0 && !sums.pending && sums.data ? goneText(sums.data, log.data!.total > 0) : '';

  // What was pressed and has no field of its own. The requests found say what it is called.
  const first = log.data?.data[0];
  const chips = ([
    ['org_id', 'Organization', orgs.nameOf(asked.org_id)],
    ['app_id', 'Application', apps.find(a => a.id === asked.app_id)?.name],
    ['key_id', 'API key', first?.key_name],
    ['user_id', 'Person', first?.user_email],
  ] as const).filter(([name]) => asked[name] !== '');

  return (
    <div>
      <ListHead testid="spend" onRefresh={() => { report.reload(); log.reload(); }}
        about={<>
          {orgs.operator ? 'What each organization of this gateway uses: its requests and what they cost, never what was asked for.' : 'The whole organization’s, across its applications.'} Every
          request is counted for its key, person, end user (<code>x-litegen-end-user</code>) and tags (<code>x-litegen-tags</code>). Press a row to see it alone. Days are UTC.
        </>}
        csv={shown && (() => Promise.resolve({
          blob: new Blob([reportCsv(rowsBy.value, shown.data)], { type: 'text/csv;charset=utf-8' }),
          left: shown.truncated ? `The file holds ${shown.data.length.toLocaleString()} groups, ${newestFirst ? 'the latest' : 'the dearest'}. Narrow the report to export the others.` : '',
        }))} />
      <FilterBar testid="spend" list={list} filters={[
        { name: 'from', label: 'From', when: 'day' },
        { name: 'to', label: 'To', when: 'day' },
        orgs.operator && { name: 'org_id', label: 'Organization', choices: orgs.choices },
        { name: 'end_user', label: 'End user' },
        { name: 'tag', label: 'Tag' },
        { name: 'model', label: 'Model', choices: used.data?.models ?? [] },
        { name: 'provider', label: 'Provider', choices: used.data?.providers ?? [] },
        { name: 'status', label: 'Status', choices: STATUSES },
      ]}>
        <span className="row-actions" role="group" aria-label="Days">
          {rangesOf().map(({ label, from, to }) => (
            <button key={label} type="button" className="btn btn-small" aria-pressed={asked.from === from && asked.to === to} onClick={() => list.apply({ from, to })}>{label}</button>
          ))}
        </span>
      </FilterBar>
      {(times || chips.length > 0) && (
        <div className="chips">
          {times && <Chip name="times" label={times.label} back="Whole days again" onBack={() => list.apply({ ...list.applied, ...whole })}>{times.text}</Chip>}
          {chips.map(([name, label, called]) => (
            <Chip key={name} name={name} label={label} back={`Every ${label.toLowerCase()} again`} onBack={() => list.apply({ ...list.applied, [name]: '' })}>{called ?? shortId(asked[name])}</Chip>
          ))}
        </div>
      )}

      <ErrorBanner error={used.error} testid="spend-used-error" onRetry={used.reload} />
      <ErrorBanner error={orgs.error} testid="spend-orgs-error" onRetry={orgs.reload} />
      <ErrorBanner error={report.error} testid="spend-error" onRetry={report.reload} />
      {report.loading && <div className="loading">Loading…</div>}
      {shown && (
        <>
          <div className="stat-grid" aria-busy={report.pending}>
            <Stat label="Total cost" testid="spend-total"><Total usd={shown.total_cost_usd} /></Stat>
            <Stat label="Requests" testid="spend-requests">{shown.total_requests.toLocaleString()}</Stat>
            {failed !== undefined && (
              <Stat label="Failed" tone={failed > 0 ? 'red' : undefined} testid="spend-failed">{failed.toLocaleString()}{failed > 0 && <small> ({shareText(failed, shown.total_requests)})</small>}</Stat>
            )}
          </div>

          <Card title="Spend by" titleId="spend-by" beside={(
            <select className="input" aria-labelledby="spend-by" value={by} data-testid="spend-group-by" onChange={e => list.apply({ ...list.applied, group: e.target.value })}>
              {groups.map(o => <option key={o.value} value={o.value}>{o.label}</option>)}
            </select>
          )}>
            {span && rows.length > 0 && <OverTime bars={overTime(rows, span)} to={barLeads} />}
            <Table testid="spend-report" rows={rows} most={all ? undefined : FIRST} idOf={rowId} rowTestid={() => 'spend-report-row'} busy={report.pending} emptyTestid="spend-report-empty"
              empty={<>No requests in this time.{orgs.operator && <> Provider keys, models and limits are under <Link to="/gateway">Gateway</Link>.</>}</>}
              opens={{ onPress: press, only: r => filterOf(rowsBy.value, r) !== null, label: r => `Only ${namesOf(r).filter(Boolean).join(' of ')}` }}
              columns={[
                {
                  head: rowsBy.label,
                  share: 60,
                  cell: r => {
                    const [name, whose] = namesOf(r);
                    return <><span title={name}>{name}</span>{whose && <span className="muted small" title={whose}>{whose}</span>}</>;
                  },
                },
                { head: 'Requests', className: 'nowrap', cell: r => r.requests.toLocaleString() },
                { head: 'Failed', className: 'nowrap', phone: false, cell: r => (r.failed_requests > 0 ? `${r.failed_requests.toLocaleString()} (${shareText(r.failed_requests, r.requests)})` : '0') },
                { head: 'Cost', className: 'nowrap', cell: r => <Total usd={r.cost_usd} /> },
                { head: 'Cost compared', className: 'part-cell', wideOnly: true, cell: r => r.cost_usd > 0 && <div className="part" style={{ width: `${(r.cost_usd / dearest) * 100}%` }} /> },
              ]} />
            {!all && rows.length > FIRST && (
              <p className="form-actions"><button type="button" className="btn" data-testid="spend-show-all" onClick={() => setAllOf(`${question}:${by}`)}>Show all {rows.length.toLocaleString()}</button></p>
            )}
            {shown.truncated && (
              <p className="note-warn" data-testid="spend-truncated">There are more groups than the {rows.length.toLocaleString()} listed here. The totals above count every request.</p>
            )}
          </Card>
        </>
      )}

      <Card title="These requests" beside={log.data && <span className="muted" data-testid="spend-log-total">{log.data.total.toLocaleString()} in the log</span>}>
        <ErrorBanner error={log.error} testid="spend-log-error" onRetry={log.reload} />
        {log.loading && <div className="muted">Loading…</div>}
        {log.data && (
          <>
            <RequestTable testid="spend-log" rows={log.data.data} busy={log.pending} onOpen={r => go({ log: r.id })}
              empty={apart <= 0 ? 'No requests in this time.' : gone ? <span data-testid="spend-log-gone">{gone}</span> : 'The log has none of these requests.'}
              place={orgs.place ?? (apps.length > 1 ? { head: 'Application', of: r => ('app_id' in r && (r.app_name ?? apps.find(a => a.id === r.app_id)?.name)) || '—' } : undefined)} />
            {gone && log.data.total > 0 && <p className="hint" data-testid="spend-log-gone">{gone}</p>}
            <Pager testid="spend-log" page={list.page} pages={log.data.total_pages} onPage={list.goTo} />
          </>
        )}
      </Card>
      {open && <TracePanel key={open} id={open} row={log.data?.data.find(r => r.id === open)} allApps onClose={() => go({ log: '' })} />}
    </div>
  );
}

/** Of `n` requests there is only what they add up to. `more`: than the log has. */
const goneText = (n: number, more: boolean) => (n === 1
  ? `1 ${more ? 'more ' : ''}request was made in an application that was deleted since: what it cost is kept, the request is not.`
  : `${n.toLocaleString()} ${more ? 'more ' : ''}requests were made in applications that were deleted since: what they cost is kept, the requests are not.`);

/** What the page is narrowed to and has no field for, and the way back from it. */
function Chip({ name, label, back, onBack, children }: { name: string; label: string; back: string; onBack: () => void; children: ReactNode }) {
  return (
    <span className="chip" data-testid={`spend-chip-${name}`}>
      {label}: <strong>{children}</strong>
      <button type="button" className="link-button" aria-label={back} onClick={onBack}>✕</button>
    </span>
  );
}
