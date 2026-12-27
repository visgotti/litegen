import { useState } from 'react';
import { Link } from 'react-router-dom';
import ErrorBanner from '../components/ErrorBanner';
import FilterBar from '../components/FilterBar';
import ListHead from '../components/ListHead';
import OverTime from '../components/OverTime';
import Pager from '../components/Pager';
import RequestTable from '../components/RequestTable';
import Table from '../components/Table';
import Total from '../components/Total';
import TracePanel from '../components/TracePanel';
import { hoursOf, overTime, spanBetween, type Bar } from '../components/over-time';
import { STATUSES, shortId } from '../components/requests';
import { useTenant } from '../context/tenant';
import { toLocalField } from '../dates';
import { useListFilters } from '../hooks/useListFilters';
import { useLoad } from '../hooks/useLoad';
import { useOrgs } from '../hooks/useOrgs';
import { useUsed } from '../hooks/useUsed';
import { shareText } from '../numbers';
import { queryOf } from '../query';
import { readSpend, readSpendLog, type RequestRow, type SpendRow } from '../reads';
import { GROUPS, filterOf, isoDay, labelOf, nextGroup, rangesOf, reportCsv } from './spend-data';
import '../management.css';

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
  const [open, setOpen] = useState<RequestRow | null>(null);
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

  const press = (row: SpendRow) => {
    const alone = filterOf(rowsBy.value, row.group!);
    if (!alone) return;
    const next = { ...list.applied, ...alone };
    list.apply({ ...next, group: nextGroup(rowsBy.value, next) });
  };
  const pressable = (row: SpendRow) => row.group != null && filterOf(rowsBy.value, row.group) !== null;

  // One day by its hours, and more by the day: where a day begins the report's days do, in UTC.
  const days = rows.flatMap(r => r.group ?? []).sort();
  const span = rowsBy.value === 'hour' ? (asked.from !== '' && asked.from === asked.to ? hoursOf(asked.from) : null)
    : rowsBy.value === 'day' && days.length > 0 ? spanBetween(asked.from || days[0], asked.to || days.at(-1)!) : null;
  const barLeads = (bar: Bar) => (rowsBy.value === 'hour'
    ? `/logs?${queryOf({ ...asked, app_id: undefined, from: toLocalField(bar.from), to: toLocalField(bar.to) })}`
    : `/spend?${queryOf({ ...asked, from: bar.from, to: bar.to, group: nextGroup('day', { ...asked, from: bar.from, to: bar.to }) })}`);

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
      <ListHead title="Spend" testid="spend" onRefresh={() => { report.reload(); log.reload(); }}
        csv={shown && (() => Promise.resolve({
          blob: new Blob([reportCsv(rowsBy.value, shown.data)], { type: 'text/csv;charset=utf-8' }),
          left: shown.truncated ? `The file holds ${shown.data.length.toLocaleString()} groups, ${newestFirst ? 'the latest' : 'the dearest'}. Narrow the report to export the others.` : '',
        }))} />
      <p className="mg-hint">
        {orgs.operator ? 'What each organization of this gateway uses: its requests and what they cost, never what was asked for.' : 'The whole organization’s, across its applications.'} Every
        request is counted for its key, person, end user (<code>x-litegen-end-user</code>) and tags (<code>x-litegen-tags</code>). Press a row to see it alone. Days are UTC.
      </p>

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
            <button key={label} type="button" className="btn btn-secondary btn-small" aria-pressed={asked.from === from && asked.to === to} onClick={() => list.apply({ from, to })}>{label}</button>
          ))}
        </span>
      </FilterBar>
      {chips.length > 0 && (
        <div className="chips">
          {chips.map(([name, label, called]) => (
            <span key={name} className="chip" data-testid={`spend-chip-${name}`}>
              {label}: <strong>{called ?? shortId(asked[name])}</strong>
              <button type="button" className="link-button" aria-label={`Every ${label.toLowerCase()} again`} onClick={() => list.apply({ ...list.applied, [name]: '' })}>✕</button>
            </span>
          ))}
        </div>
      )}

      <ErrorBanner error={used.error} testid="spend-used-error" onRetry={used.reload} />
      <ErrorBanner error={orgs.error} testid="spend-orgs-error" onRetry={orgs.reload} />
      <ErrorBanner error={report.error} testid="spend-error" onRetry={report.reload} />
      {report.loading && <div className="loading">Loading spend…</div>}
      {shown && (
        <>
          <div className="stat-grid" aria-busy={report.pending}>
            <div className="stat-card">
              <div className="label">Total spend</div>
              <div className="value blue" data-testid="spend-total"><Total usd={shown.total_cost_usd} /></div>
            </div>
            <div className="stat-card">
              <div className="label">Requests</div>
              <div className="value" data-testid="spend-requests">{shown.total_requests.toLocaleString()}</div>
            </div>
            {failed !== undefined && (
              <div className="stat-card">
                <div className="label">Failed</div>
                <div className={failed > 0 ? 'value red' : 'value'} data-testid="spend-failed">{failed.toLocaleString()}{failed > 0 && <small> ({shareText(failed, shown.total_requests)})</small>}</div>
              </div>
            )}
          </div>

          <div className="mg-card">
            <div className="mg-card-head">
              <h3 id="spend-by">Spend by</h3>
              <select className="input" aria-labelledby="spend-by" value={by} data-testid="spend-group-by" onChange={e => list.apply({ ...list.applied, group: e.target.value })}>
                {groups.map(o => <option key={o.value} value={o.value}>{o.label}</option>)}
              </select>
            </div>
            {rows.length === 0 ? (
              <div className="mg-muted" data-testid="spend-report-empty">
                No spend in this range.{orgs.operator && <> Vendor keys, models and limits are under <Link className="text-link" to="/gateway">Gateway</Link>.</>}
              </div>
            ) : (
              <>
                {span && <OverTime bars={overTime(rows, span)} to={barLeads} />}
                <Table testid="spend-report" rows={all ? rows : rows.slice(0, FIRST)} idOf={r => r.group ?? ''} rowTestid={() => 'spend-report-row'} busy={report.pending} empty=""
                  opens={{ onPress: press, only: pressable, label: r => `Only ${labelOf(rowsBy.value, r)}` }}
                  columns={[
                    { head: rowsBy.label, share: 60, cell: r => <span className={r.name ? undefined : 'mg-mono'} title={labelOf(rowsBy.value, r)}>{labelOf(rowsBy.value, r)}</span> },
                    { head: 'Requests', className: 'nowrap', cell: r => r.requests.toLocaleString() },
                    { head: 'Failed', className: 'nowrap', phone: false, cell: r => (r.failed_requests > 0 ? `${r.failed_requests.toLocaleString()} (${shareText(r.failed_requests, r.requests)})` : '0') },
                    { head: 'Cost', className: 'nowrap', cell: r => <Total usd={r.cost_usd} /> },
                    { head: 'Cost compared', className: 'mg-bar-cell', wideOnly: true, cell: r => r.cost_usd > 0 && <div className="mg-bar" style={{ width: `${(r.cost_usd / dearest) * 100}%` }} /> },
                  ]} />
                {!all && rows.length > FIRST && (
                  <p className="mg-actions"><button type="button" className="btn btn-secondary" data-testid="spend-show-all" onClick={() => setAllOf(`${question}:${by}`)}>Show all {rows.length.toLocaleString()}</button></p>
                )}
              </>
            )}
            {shown.truncated && (
              <p className="note-warn" data-testid="spend-truncated">There are more groups than the {rows.length.toLocaleString()} listed here. The totals above count every request.</p>
            )}
          </div>
        </>
      )}

      <div className="mg-card">
        <div className="mg-card-head"><h3>These requests</h3>{log.data && <span className="mg-muted" data-testid="spend-log-total">{log.data.total.toLocaleString()} requests</span>}</div>
        <ErrorBanner error={log.error} testid="spend-log-error" onRetry={log.reload} />
        {log.loading && <div className="mg-muted">Loading…</div>}
        {log.data && (
          <>
            <RequestTable testid="spend-log" rows={log.data.data} busy={log.pending} onOpen={setOpen} empty="No requests in this range."
              place={orgs.place ?? (apps.length > 1 ? { head: 'Application', of: r => ('app_id' in r && (r.app_name ?? apps.find(a => a.id === r.app_id)?.name)) || '—' } : undefined)} />
            <Pager testid="spend-log" page={list.page} pages={log.data.total_pages} onPage={list.goTo} />
          </>
        )}
      </div>
      {open && <TracePanel key={open.id} id={open.id} row={open} onClose={() => setOpen(null)} />}
    </div>
  );
}
