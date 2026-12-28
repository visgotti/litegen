import { Link, useSearchParams } from 'react-router-dom';
import type { ProxyStats } from '@litegen/sdk';
import Card from '../components/Card';
import ErrorBanner from '../components/ErrorBanner';
import GetStarted from '../components/GetStarted';
import KeyAllowance from '../components/KeyAllowance';
import KeySpent from '../components/KeySpent';
import ListHead from '../components/ListHead';
import OverTime from '../components/OverTime';
import Stat from '../components/Stat';
import Table from '../components/Table';
import Total from '../components/Total';
import { overTime, spanOf, type Bar } from '../components/over-time';
import { actsIn } from '../components/permissions';
import { useCan } from '../components/useCan';
import { useTenant } from '../context/tenant';
import { toLocalField, tookText } from '../dates';
import { useLive } from '../hooks/useLive';
import { useLoad } from '../hooks/useLoad';
import { shareText } from '../numbers';
import { queryOf, type Asked } from '../query';
import { readSpend } from '../reads';
import { client } from '../sdk-client';
import { budgetsByShare, mostUsed, successRate } from './overview-data';

/** The spans the page offers, in days; the server takes any from 1 to 365. */
const PERIODS = [1, 7, 30, 90, 365];
/** How many keys' budgets have a row here. The others are further from their end, and on the API keys page. */
const BUDGETS = 8;

/** To the requests asked for so, from one moment, and to another or until now. */
type Leads = (asked: Asked, from: string, to?: string) => string;

/** How the active application is used: its requests, their cost and their speed. */
export default function Overview() {
  const { activeApp, who } = useTenant();
  const app_id = actsIn(who, activeApp) ?? undefined;
  const [params, setParams] = useSearchParams();
  const days = PERIODS.find(d => String(d) === params.get('days')) ?? 30;
  const live = useLive('overview');
  const stats = useLoad(`stats:${days}`, signal => client.stats.get({ days }, signal), live.again);
  const time = useLoad(`time:${days}`, async signal => {
    const span = spanOf(days, new Date());
    const { data } = await readSpend({ group_by: span.groupBy, from: span.from, app_id }, signal);
    return { unit: span.unit, bars: overTime(data, span) };
  }, live.again);
  // An API key without the admin scope reads no keys.
  const can = useCan();
  const mayKeys = can('key:read:own') || can('key:read:any');
  const keys = useLoad(mayKeys ? 'keys' : null, signal => client.keys.list(signal), live.again);
  const budgets = budgetsByShare(keys.data ?? []);
  // Whoever signed in with a key of an organization's has no page that says what it may still do. The master key may do anything.
  const mine = useLoad(who?.kind === 'key' && who.id ? 'mine' : null, signal => client.limits.mine(signal), live.again);

  const spend = (asked: Asked) => `/spend?${queryOf({ app_id, ...asked })}`;
  // These figures count everybody's requests. The log has them for whoever may read them all, and else only their own: Spend lists every one to all.
  const everybodys = can('generation:read:any') || can('key:read:any');
  const leads: Leads = (asked, from, to) => (everybodys ? `/logs?${queryOf({ ...asked, from: toLocalField(from), to: toLocalField(to) })}` : spend({ ...asked, from, to }));
  // What a day or a week cost, and on what, the Spend page says, whose days are the same.
  const then = (bar: Bar) => (time.data?.unit === 'hour' ? leads({}, bar.from, bar.to) : spend({ from: bar.from, to: bar.to, group: 'model' }));

  return (
    <div>
      <ListHead testid="overview" live={live} onRefresh={() => { stats.reload(); time.reload(); keys.reload(); mine.reload(); }}>
        <select className="input" aria-label="Period" data-testid="overview-period" value={days} onChange={e => setParams({ days: e.target.value }, { replace: true })}>
          {PERIODS.map(d => <option key={d} value={d}>{d === 1 ? 'Last 24 hours' : `Last ${d} days`}</option>)}
        </select>
      </ListHead>

      <GetStarted requests={stats.data?.total_requests} onFirst={stats.reload} />
      <ErrorBanner error={stats.error} testid="overview-error" onRetry={stats.reload} />
      {stats.loading && <div className="loading">Loading…</div>}
      {stats.data && <Figures stats={stats.data} leads={leads} />}

      <Card title={<>Over time{time.data && <small> {time.data.unit === 'hour' ? 'by the hour' : `by the ${time.data.unit}, in UTC`}</small>}</>} testid="overview-over-time" busy={time.pending}>
        <ErrorBanner error={time.error} testid="overview-over-time-error" onRetry={time.reload} />
        {time.loading && <div className="muted">Loading…</div>}
        {time.data && (time.data.bars.some(b => b.requests > 0) ? <OverTime bars={time.data.bars} to={then} /> : <div className="table-container empty">No requests in this time.</div>)}
      </Card>

      <ErrorBanner error={mine.error} testid="overview-key-error" onRetry={mine.reload} />
      {mine.data && <KeyAllowance mine={mine.data} busy={mine.pending} />}

      {stats.data && stats.data.total_requests > 0 && <ByProviderAndModel stats={stats.data} leads={leads} busy={stats.pending} />}

      {mayKeys && (
        <Card title="Budgets of API keys" testid="overview-quota-table">
          <ErrorBanner error={keys.error} testid="overview-keys-error" onRetry={keys.reload} />
          {keys.loading && <div className="muted">Loading…</div>}
          {keys.data && <KeyBudgets rows={budgets.slice(0, BUDGETS)} />}
          {budgets.length > BUDGETS && <p className="hint"><Link to="/keys">{budgets.length - BUDGETS} more keys</Link> have used less of theirs.</p>}
        </Card>
      )}
    </div>
  );
}

/** What the chosen time came to, and below it how things go just now. */
function Figures({ stats, leads }: { stats: ProxyStats; leads: Leads }) {
  const { p50_ms, p95_ms, p99_ms, sample_count, window_minutes } = stats.latency_percentiles;
  const { failed_requests: failed } = stats;
  const rate = successRate(stats);
  // No finished request in the window has no time it took, which is not a fast one.
  const took = (ms: number) => (sample_count > 0 ? tookText(ms) : '—');
  const lately = `in the last ${window_minutes} minutes`;
  return (
    <>
      <div className="stat-grid">
        <Stat label="Requests" to={leads({}, stats.since)}>{stats.total_requests.toLocaleString()}</Stat>
        <Stat label="Success rate" tone={rate === '—' ? undefined : 'green'} to={failed > 0 ? leads({ status: 'failed' }, stats.since) : undefined} note={failed > 0 && <span className="said-no">{failed.toLocaleString()} failed</span>}>{rate}</Stat>
        <Stat label="Total cost"><Total usd={stats.total_cost_usd} /></Stat>
        <Stat label="Average time">{stats.total_requests > 0 ? tookText(stats.avg_latency_ms) : '—'}</Stat>
      </div>
      <div className="stat-grid">
        <Stat label="Requests" note="in the last minute">{stats.requests_per_minute.toLocaleString()}</Stat>
        <Stat label="Half done within" note={lately} testid="overview-p50">{took(p50_ms)}</Stat>
        <Stat label="95% done within" note={lately} testid="overview-p95">{took(p95_ms)}</Stat>
        <Stat label="99% done within" note={lately} testid="overview-p99">{took(p99_ms)}</Stat>
      </div>
    </>
  );
}

/** A bar as long as its part of the largest, beside its number. */
const bar = (part: number, most: number) => part > 0 && <div className="part" style={{ width: `${(part / most) * 100}%` }} />;

function ByProviderAndModel({ stats, leads, busy }: { stats: ProxyStats; leads: Leads; busy: boolean }) {
  const providers = [...stats.providers_used].sort((a, b) => b.cost_usd - a.cost_usd || b.requests - a.requests);
  const dearest = Math.max(...providers.map(p => p.cost_usd));
  const { named, others } = mostUsed(stats);
  const most = Math.max(...named.map(m => m.requests), others?.requests ?? 0);
  return (
    <>
      <Card title="By provider">
        <Table testid="overview-providers" rows={providers} idOf={p => p.provider} rowTestid={p => `overview-provider-${p.provider}`} busy={busy} empty="No requests in this time."
          columns={[
            { head: 'Provider', cell: p => <Link to={leads({ provider: p.provider }, stats.since)}>{p.provider}</Link> },
            { head: 'Requests', className: 'nowrap', cell: p => p.requests.toLocaleString() },
            {
              head: 'Failed',
              className: 'nowrap',
              cell: p => (p.failures === 0 ? '0' : (
                <Link to={leads({ provider: p.provider, status: 'failed' }, stats.since)}>{p.failures.toLocaleString()} ({shareText(p.failures, p.requests)})</Link>
              )),
            },
            { head: 'Average time', className: 'nowrap', phone: false, cell: p => tookText(p.avg_latency_ms) },
            { head: 'Cost', cell: p => <Total usd={p.cost_usd} /> },
            { head: 'Cost compared', className: 'part-cell', phone: false, cell: p => bar(p.cost_usd, dearest) },
          ]} />
      </Card>
      <Card title="By model">
        <Table testid="overview-models" rows={others ? [...named, null] : named} idOf={m => m?.model ?? ''} rowTestid={m => `overview-model-${m?.model ?? 'others'}`} busy={busy} empty="No requests in this time."
          columns={[
            { head: 'Model', share: 40, cell: m => (m ? <Link className="mono" title={m.model} to={leads({ model: m.model }, stats.since)}>{m.model}</Link> : <span className="muted">all others</span>) },
            { head: 'Requests', cell: m => (m ?? others!).requests.toLocaleString() },
            { head: 'Requests compared', className: 'part-cell', phone: false, cell: m => bar((m ?? others!).requests, most) },
            { head: 'Average time', className: 'nowrap', phone: false, cell: m => (m ? tookText(m.avg_latency_ms) : '—') },
            { head: 'Cost', cell: m => <Total usd={(m ?? others!).cost_usd} /> },
          ]} />
      </Card>
    </>
  );
}

/** The keys nearest the end of what they may spend, for good or for a while. */
function KeyBudgets({ rows }: { rows: ReturnType<typeof budgetsByShare> }) {
  return (
    <Table rows={rows} idOf={r => r.key.id} rowTestid={r => `overview-quota-row-${r.key.id}`}
      empty={<>No key in use has a quota or a budget of its own. They are set under <Link to="/keys">API keys</Link> and <Link to="/budgets">Budgets</Link>.</>}
      columns={[
        { head: 'Key', cell: r => <Link to={`/keys?key=${r.key.id}`}>{r.key.name}</Link> },
        { head: 'Spent', cell: r => <div className="budget-cell"><KeySpent of={r.key} /></div> },
        { head: 'Left', phone: false, cell: r => <Total usd={Math.max(0, r.budget.max_budget_usd - r.budget.spend_usd)} /> },
        { head: 'Requests / minute', phone: false, cell: r => r.key.rpm_limit?.toLocaleString() ?? '—' },
      ]} />
  );
}
