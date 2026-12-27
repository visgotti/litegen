import type { ReactNode } from 'react';
import { Link, useSearchParams } from 'react-router-dom';
import type { ApiKeyInfo, ProxyStats } from '@litegen/sdk';
import ErrorBanner from '../components/ErrorBanner';
import GetStarted from '../components/GetStarted';
import ListHead from '../components/ListHead';
import OverTime from '../components/OverTime';
import Table from '../components/Table';
import Total from '../components/Total';
import { overTime, spanOf, type Bar } from '../components/over-time';
import { useCan } from '../components/useCan';
import { useTenant } from '../context/tenant';
import { toLocalField, tookText } from '../dates';
import { useLive } from '../hooks/useLive';
import { useLoad } from '../hooks/useLoad';
import { shareText } from '../numbers';
import { queryOf, type Asked } from '../query';
import { readSpend } from '../reads';
import { client } from '../sdk-client';
import { quotaText } from './key-quota';
import { mostUsed, quotasByShare, successRate } from './overview-data';
import '../management.css';

/** The spans the page offers, in days; the server takes any from 1 to 365. */
const PERIODS = [1, 7, 30, 90, 365];
/** How many keys' quotas have a row here. The others are further from their end, and on the API Keys page. */
const QUOTAS = 8;

const logs = (asked: Asked) => `/logs?${queryOf(asked)}`;

/** How the active application is used: its requests, their cost and their speed. */
export default function Overview() {
  const { apps, activeApp } = useTenant();
  const [params, setParams] = useSearchParams();
  const days = PERIODS.find(d => String(d) === params.get('days')) ?? 30;
  const live = useLive('overview');
  const stats = useLoad(`stats:${days}`, signal => client.stats.get({ days }, signal), live.again);
  const time = useLoad(`time:${days}`, async signal => {
    const span = spanOf(days, new Date());
    const { data } = await readSpend({ group_by: span.groupBy, from: span.from, app_id: activeApp ?? undefined }, signal);
    return { unit: span.unit, bars: overTime(data, span) };
  }, live.again);
  // An API key without the admin scope reads no keys.
  const can = useCan();
  const mayKeys = can('key:read:own') || can('key:read:any');
  const keys = useLoad(mayKeys ? 'keys' : null, signal => client.keys.list(signal), live.again);
  const quotas = quotasByShare(keys.data ?? []);

  // An hour's requests are in the log; what a day or a week cost, and on what, the Spend page says, whose days are the same.
  const then = (bar: Bar) => (time.data?.unit === 'hour'
    ? logs({ from: toLocalField(bar.from), to: toLocalField(bar.to) })
    : `/spend?${queryOf({ from: bar.from, to: bar.to, group: 'model', app_id: activeApp ?? undefined })}`);

  return (
    <div>
      <ListHead title="Overview" testid="overview" live={live} onRefresh={() => { stats.reload(); time.reload(); keys.reload(); }}>
        <select className="input" aria-label="Period" data-testid="overview-period" value={days} onChange={e => setParams({ days: e.target.value }, { replace: true })}>
          {PERIODS.map(d => <option key={d} value={d}>{d === 1 ? 'Last 24 hours' : `Last ${d} days`}</option>)}
        </select>
      </ListHead>

      <GetStarted requests={stats.data?.total_requests} onFirst={stats.reload} />
      <ErrorBanner error={stats.error} testid="overview-error" onRetry={stats.reload} />
      {stats.loading && <div className="loading">Loading stats…</div>}
      {stats.data && <Figures stats={stats.data} app={apps.find(a => a.id === activeApp)?.name} />}

      <div className="chart-container" data-testid="overview-over-time" aria-busy={time.pending}>
        <h3 className="chart-title">Over time{time.data && <small className="mg-muted"> {time.data.unit === 'hour' ? 'by the hour' : `by the ${time.data.unit}, in UTC`}</small>}</h3>
        <ErrorBanner error={time.error} testid="overview-over-time-error" onRetry={time.reload} />
        {time.loading && <div className="mg-muted">Loading…</div>}
        {time.data && (time.data.bars.some(b => b.requests > 0) ? <OverTime bars={time.data.bars} to={then} /> : <div className="mg-muted">No requests in this time.</div>)}
      </div>

      {stats.data && stats.data.total_requests > 0 && <ByProviderAndModel stats={stats.data} busy={stats.pending} />}

      {mayKeys && (
        <div className="chart-container" data-testid="overview-quota-table">
          <h3 className="chart-title">Quota usage</h3>
          <ErrorBanner error={keys.error} testid="overview-keys-error" onRetry={keys.reload} />
          {keys.loading && <div className="mg-muted">Loading…</div>}
          {keys.data && quotas.length === 0 && <div className="mg-muted">No active key has a quota.</div>}
          {quotas.length > 0 && <Quotas keys={quotas.slice(0, QUOTAS)} />}
          {quotas.length > QUOTAS && <p className="mg-muted mg-small"><Link className="text-link" to="/keys">{quotas.length - QUOTAS} more keys</Link> have used less of theirs.</p>}
        </div>
      )}
    </div>
  );
}

function Figures({ stats, app }: { stats: ProxyStats; app?: string }) {
  const { p50_ms, p95_ms, p99_ms, sample_count, window_minutes } = stats.latency_percentiles;
  // No finished request in the window has no latency, which is not a fast one.
  const took = (ms: number) => (sample_count > 0 ? tookText(ms) : '—');
  return (
    <>
      <p className="mg-hint" data-testid="overview-since">
        Requests{app ? ` of ${app}` : ''} since {new Date(stats.since).toLocaleString()}. The RPM is the last minute&apos;s, the percentiles
        the last {window_minutes} minutes&apos;.
      </p>
      <div className="stat-grid">
        <Stat label="Total Requests" value={stats.total_requests.toLocaleString()} tone="blue" to={logs({ from: toLocalField(stats.since) })} />
        <Stat label="Success Rate" value={successRate(stats)} tone="green" />
        <Stat label="Failed Requests" value={stats.failed_requests.toLocaleString()} tone="red" to={stats.failed_requests > 0 ? logs({ status: 'failed', from: toLocalField(stats.since) }) : undefined} />
        <Stat label="Total Cost" value={<Total usd={stats.total_cost_usd} />} />
        <Stat label="Avg Latency" value={stats.total_requests > 0 ? tookText(stats.avg_latency_ms) : '—'} />
        <Stat label="RPM" value={stats.requests_per_minute.toLocaleString()} tone="blue" />
        <Stat label="P50 Latency" value={took(p50_ms)} testid="overview-p50" />
        <Stat label="P95 Latency" value={took(p95_ms)} testid="overview-p95" />
        <Stat label="P99 Latency" value={took(p99_ms)} testid="overview-p99" />
      </div>
    </>
  );
}

function Stat({ label, value, tone, testid, to }: { label: string; value: ReactNode; tone?: 'blue' | 'green' | 'red'; testid?: string; to?: string }) {
  const card = (
    <>
      <div className="label">{label}</div>
      <div className={tone ? `value ${tone}` : 'value'}>{value}</div>
    </>
  );
  return to ? <Link className="stat-card" data-testid={testid} to={to}>{card}</Link> : <div className="stat-card" data-testid={testid}>{card}</div>;
}

/** A bar as long as its part of the largest, beside its number. */
const bar = (part: number, most: number) => part > 0 && <div className="mg-bar" style={{ width: `${(part / most) * 100}%` }} />;

function ByProviderAndModel({ stats, busy }: { stats: ProxyStats; busy: boolean }) {
  const since = { from: toLocalField(stats.since) };
  const providers = [...stats.providers_used].sort((a, b) => b.cost_usd - a.cost_usd || b.requests - a.requests);
  const dearest = Math.max(...providers.map(p => p.cost_usd));
  const { named, others } = mostUsed(stats);
  const most = Math.max(...named.map(m => m.requests), others?.requests ?? 0);
  return (
    <>
      <div className="chart-container">
        <h3 className="chart-title">By provider</h3>
        <Table testid="overview-providers" rows={providers} idOf={p => p.provider} rowTestid={p => `overview-provider-${p.provider}`} busy={busy} empty="No requests in this time."
          columns={[
            { head: 'Provider', cell: p => <Link className="text-link" to={logs({ provider: p.provider, ...since })}>{p.provider}</Link> },
            { head: 'Requests', className: 'nowrap', cell: p => p.requests.toLocaleString() },
            {
              head: 'Failed',
              className: 'nowrap',
              cell: p => (p.failures === 0 ? '0' : (
                <Link className="text-link" to={logs({ provider: p.provider, status: 'failed', ...since })}>{p.failures.toLocaleString()} ({shareText(p.failures, p.requests)})</Link>
              )),
            },
            { head: 'Average time', className: 'nowrap', phone: false, cell: p => tookText(p.avg_latency_ms) },
            { head: 'Cost', cell: p => <Total usd={p.cost_usd} /> },
            { head: 'Cost compared', className: 'mg-bar-cell', phone: false, cell: p => bar(p.cost_usd, dearest) },
          ]} />
      </div>
      <div className="chart-container">
        <h3 className="chart-title">By model</h3>
        <Table testid="overview-models" rows={others ? [...named, null] : named} idOf={m => m?.model ?? ''} rowTestid={m => `overview-model-${m?.model ?? 'others'}`} busy={busy} empty="No requests in this time."
          columns={[
            { head: 'Model', share: 40, cell: m => (m ? <Link className="text-link mg-mono" title={m.model} to={logs({ model: m.model, ...since })}>{m.model}</Link> : <span className="mg-muted">all others</span>) },
            { head: 'Requests', cell: m => (m ?? others!).requests.toLocaleString() },
            { head: 'Requests compared', className: 'mg-bar-cell', phone: false, cell: m => bar((m ?? others!).requests, most) },
            { head: 'Average time', className: 'nowrap', phone: false, cell: m => (m ? tookText(m.avg_latency_ms) : '—') },
            { head: 'Cost', cell: m => <Total usd={(m ?? others!).cost_usd} /> },
          ]} />
      </div>
    </>
  );
}

function Quotas({ keys }: { keys: ApiKeyInfo[] }) {
  const share = (k: ApiKeyInfo) => (k.token_quota! > 0 ? Math.min(100, (k.tokens_used / k.token_quota!) * 100) : 100);
  return (
    <Table rows={keys} idOf={k => k.id} rowTestid={k => `overview-quota-row-${k.id}`} empty=""
      columns={[
        { head: 'Key', cell: k => <Link className="text-link" to={`/keys?key=${k.id}`}>{k.name}</Link> },
        {
          head: 'Used / total',
          cell: k => (
            <div style={{ minWidth: 'min(200px, 45vw)' }}>
              <div className="mg-small">{quotaText(k)}</div>
              <div className="mg-meter-track"><div className={`mg-meter-fill mg-${share(k) >= 100 ? 'exhausted' : share(k) > 80 ? 'warning' : 'uncapped'}`} style={{ width: `${share(k)}%` }} /></div>
            </div>
          ),
        },
        { head: 'Remaining', phone: false, cell: k => <Total usd={Math.max(0, k.token_quota! - k.tokens_used)} /> },
        { head: 'Requests / minute', phone: false, cell: k => k.rpm_limit?.toLocaleString() ?? '—' },
      ]} />
  );
}
