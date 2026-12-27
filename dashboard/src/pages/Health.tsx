import { Link } from 'react-router-dom';
import ErrorBanner from '../components/ErrorBanner';
import Table from '../components/Table';
import When from '../components/When';
import { useCan } from '../components/useCan';
import { tookText } from '../dates';
import { statusOf, waitText } from '../errors';
import { useAction } from '../hooks/useAction';
import { useLoad } from '../hooks/useLoad';
import { queryOf } from '../query';
import { client } from '../sdk-client';
import { badgeOf, latelyText, leftAloneText, type HealthReport, type VendorReport } from './health-data';

/** Whether the gateway answers, and to whoever runs it whether its vendors take its keys. */
export default function Health() {
  const can = useCan();
  // A probe that fails is its answer, not a page that failed.
  const live = useLoad('live', signal => client.health.live(signal).then(() => true, () => false));
  const ready = useLoad('ready', signal => client.health.ready(signal).then(() => true, () => false));
  // A provider down is a 503 with the same report. Null for anyone but the
  // gateway's operator: it is the gateway's own vendor keys that are checked.
  const health = useLoad('health', async (signal): Promise<HealthReport | null> => {
    try {
      return await client.health.check(signal);
    } catch (e) {
      if (statusOf(e) === 403) return null;
      throw e;
    }
  });
  const clear = useAction();

  const refresh = () => { live.reload(); ready.reload(); health.reload(); };
  const clearCache = async () => {
    if (await clear.run(() => client.cache.clear(), { done: 'Cache cleared' })) health.reload();
  };
  const probe = (label: string, testid: string, good: string, bad: string, answer: boolean | undefined) => (
    <div className="stat-card">
      <div className="label">{label}</div>
      <div className={`value ${answer === undefined ? '' : answer ? 'green' : 'red'}`} data-testid={testid}>
        {answer === undefined ? '…' : answer ? `✓ ${good}` : `✗ ${bad}`}
      </div>
    </div>
  );
  const h = health.data;
  const circuits = h?.circuits ?? [];
  const minutes = h?.providers.find(p => p.recent)?.recent?.minutes;
  const failedOf = (asked: { provider: string; model?: string }) => `/logs?${queryOf({ ...asked, status: 'failed' })}`;

  return (
    <div>
      <div className="page-head">
        <h2 className="page-title">Provider Health</h2>
        <div className="row-actions">
          <button type="button" className="btn btn-secondary" onClick={refresh}>Refresh</button>
          {can('cache:clear') && <button type="button" className="btn btn-danger" disabled={clear.busy} onClick={() => void clearCache()}>Clear Cache</button>}
        </div>
      </div>
      {h?.version && <p className="mg-hint" data-testid="health-version">litegen {h.version.version}, built from {h.version.commit}</p>}
      <ErrorBanner error={clear.error} testid="health-clear-error" />
      <ErrorBanner error={health.error} testid="health-error" onRetry={health.reload} />

      <div className="stat-grid">
        {probe('Liveness', 'health-liveness-badge', 'alive', 'error', live.data)}
        {probe('Readiness', 'health-readiness-badge', 'ready', 'not ready', ready.data)}
        {h && (
          <>
            <div className="stat-card">
              <div className="label">Overall Status</div>
              <div className={`value ${h.status === 'healthy' ? 'green' : 'red'}`} data-testid="health-overall">{h.status}</div>
            </div>
            <div className="stat-card">
              <div className="label">Cache</div>
              <div className="value blue">{h.cache.enabled ? `${h.cache.entries.toLocaleString()} entries` : 'Disabled'}</div>
            </div>
          </>
        )}
      </div>

      {health.loading && <div className="loading">Asking the providers…</div>}
      {h === null && (
        <p className="mg-hint" data-testid="health-provider-note">
          Provider health is the gateway operator&apos;s: it checks the gateway&apos;s own vendor keys, so only its operator
          reads it.{can('provider_cred:write') && ' Your organization’s own provider keys are under Providers.'}
        </p>
      )}
      {circuits.length > 0 && (
        <div className="mg-card" data-testid="health-circuits">
          <div className="mg-card-head"><h3>Left alone for now</h3></div>
          <p className="mg-hint">
            These failed several times in a row, so they are sent nothing for a while and then tried again. Meanwhile a request goes to the
            model&apos;s other sources, and is refused where it has none.
          </p>
          <ul className="plain-list">
            {circuits.map(c => (
              <li key={`${c.provider}:${c.model}`}>
                <strong>{c.provider}</strong> {c.model ? <code>{c.model}</code> : 'every model, on the gateway’s own key'}
                <span className="mg-muted"> for {waitText(c.for_seconds * 1000)} more</span>{' '}
                <Link className="text-link mg-small" to={failedOf({ provider: c.provider, model: c.model ?? undefined })}>what failed</Link>
              </li>
            ))}
          </ul>
        </div>
      )}
      {h && (
        <Table rows={h.providers} idOf={p => `${p.provider}:${p.modality}`} empty="No providers configured"
          columns={[
            { head: 'Provider', cell: p => <strong>{p.provider}</strong> },
            { head: 'Modality', cell: p => <span className={`badge ${p.modality}`}>{p.modality}</span> },
            { head: 'Status', className: 'nowrap', cell: p => <span className={`badge ${badgeOf(p).tone}`}>{badgeOf(p).text}</span> },
            minutes !== undefined && {
              head: `Last ${minutes} minutes`, className: 'nowrap',
              cell: p => (p.recent && p.recent.failed > 0 ? <Link className="text-link" to={failedOf({ provider: p.provider })}>{latelyText(p.recent)}</Link> : latelyText(p.recent)),
            },
            { head: 'Message', cell: p => <>{p.message || '—'}<Keys of={p} /></> },
            { head: 'Took', className: 'nowrap', cell: p => (p.latency_ms != null ? tookText(p.latency_ms) : '—') },
            { head: 'Last checked', className: 'nowrap', wideOnly: true, cell: p => (p.last_checked ? <When at={p.last_checked} ago /> : '—') },
          ]} />
      )}
    </div>
  );
}

/** The gateway's keys at a vendor, where there are several, or where one of them is left alone: what the vendor said of each. */
function Keys({ of: { keys = [] } }: { of: VendorReport }) {
  if (keys.length < 2 && !keys.some(k => k.left_alone)) return null;
  return (
    <ul className="plain-list mg-small">
      {keys.map(k => (
        <li key={k.name}>
          <span className="mg-mono">{k.name}</span> <span className={`badge ${badgeOf(k).tone}`}>{badgeOf(k).text}</span>
          {k.left_alone && <span className="mg-muted"> {leftAloneText(k.left_alone)}</span>}
        </li>
      ))}
    </ul>
  );
}
