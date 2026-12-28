import { Link } from 'react-router-dom';
import type { HealthResponse, ProviderHealth } from '@litegen/sdk';
import Card from '../components/Card';
import ErrorBanner from '../components/ErrorBanner';
import MediaBadge from '../components/MediaBadge';
import PageHead from '../components/PageHead';
import Stat from '../components/Stat';
import Table from '../components/Table';
import When from '../components/When';
import { useCan } from '../components/useCan';
import { tookText } from '../dates';
import { statusOf, waitText } from '../errors';
import { useAction } from '../hooks/useAction';
import { useLoad } from '../hooks/useLoad';
import { queryOf, type Asked } from '../query';
import { client } from '../sdk-client';
import { badgeOf, latelyText, leftAloneText, rowIdOf } from './health-data';

/** Whether the gateway answers, and to whoever runs it whether its providers take its keys. */
export default function Health() {
  const can = useCan();
  // A probe that fails is its answer, not a page that failed.
  const live = useLoad('live', signal => client.health.live(signal).then(() => true, () => false));
  const ready = useLoad('ready', signal => client.health.ready(signal).then(() => true, () => false));
  // A provider down is a 503 with the same report. Null for anyone but the
  // gateway's operator: it is the keys they answer for that are checked.
  const health = useLoad('health', async (signal): Promise<{ report: HealthResponse; at: number } | null> => {
    try {
      return { report: await client.health.check(signal), at: Date.now() };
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
    <Stat label={label} testid={testid} tone={answer === undefined ? undefined : answer ? 'green' : 'red'}>{answer === undefined ? '…' : answer ? good : bad}</Stat>
  );
  const h = health.data && health.data.report;
  const minutes = h?.providers.find(p => p.recent)?.recent?.minutes;
  const since = health.data && minutes ? new Date(health.data.at - minutes * 60_000).toISOString() : undefined;
  // Whatever application asked is counted here. Spend has them all, and those of a type by themselves; a log has one application's.
  const failedOf = (asked: Asked) => `/spend?${queryOf({ ...asked, status: 'failed' })}`;

  return (
    <div>
      <PageHead testid="health-version" about={h && `LiteGen ${h.version.version}, built from ${h.version.commit}`}>
        <button type="button" className="btn" onClick={refresh}>Refresh</button>
        {can('cache:clear') && <button type="button" className="btn" disabled={clear.busy} onClick={() => void clearCache()}>Clear cache</button>}
      </PageHead>
      <ErrorBanner error={clear.error} testid="health-clear-error" />
      <ErrorBanner error={health.error} testid="health-error" onRetry={health.reload} />

      <div className="stat-grid">
        {probe('Gateway', 'health-liveness-badge', 'alive', 'error', live.data)}
        {probe('Database', 'health-readiness-badge', 'ready', 'not ready', ready.data)}
        {h && (
          <>
            {h.providers.length > 0 ? <Stat label="Providers" testid="health-overall" tone={h.status === 'healthy' ? 'green' : 'red'}>{h.status}</Stat> : <Stat label="Providers">none</Stat>}
            <Stat label="Cache">{h.cache.enabled ? <>{h.cache.entries.toLocaleString()} <small>entries</small></> : 'off'}</Stat>
          </>
        )}
      </div>

      {health.loading && <div className="loading">Asking the providers…</div>}
      {h === null && (
        <p className="hint" data-testid="health-provider-note">
          Whether the providers take the gateway’s own keys is for whoever runs it.{can('provider_cred:write') && ' Your organization’s own keys are under Providers.'}
        </p>
      )}
      {h && h.circuits.length > 0 && (
        <Card title="Left alone for now" testid="health-circuits" about="These failed several times in a row, so they are sent nothing for a while and then tried again. Meanwhile a request goes to the model’s other sources, and is refused where it has none.">
          <ul className="plain-list">
            {h.circuits.map(c => (
              <li key={`${c.provider}:${c.model}`}>
                <strong>{c.provider}</strong> {c.model ? <code>{c.model}</code> : 'every model, on the gateway’s own key'}
                <span className="muted"> for {waitText(c.for_seconds * 1000)} more</span>{' '}
                <Link className="small" to={failedOf({ provider: c.provider, model: c.model ?? undefined })}>what failed</Link>
              </li>
            ))}
          </ul>
        </Card>
      )}
      {h && (
        <Table rows={h.providers} idOf={rowIdOf} empty={<>No provider is set up yet. {can('system:config') && <Link to="/gateway?tab=providers">Add a provider’s key</Link>}</>}
          columns={[
            { head: 'Provider', cell: p => <strong>{p.provider}</strong> },
            { head: 'Type', cell: p => <MediaBadge type={p.modality} /> },
            { head: 'Status', className: 'nowrap', cell: p => <span className={`badge ${badgeOf(p).tone}`}>{badgeOf(p).text}</span> },
            minutes !== undefined && {
              head: `Last ${minutes} minutes`, className: 'nowrap', phone: false,
              cell: p => (p.recent && p.recent.failed > 0 ? <Link to={failedOf({ provider: p.provider, from: since, group: 'media_type' })}>{latelyText(p.recent)}</Link> : latelyText(p.recent)),
            },
            { head: 'Message', cell: p => <>{p.message || '—'}<Keys of={p} /></> },
            { head: 'Took', className: 'nowrap', phone: false, cell: p => (p.latency_ms != null ? tookText(p.latency_ms) : '—') },
            { head: 'Last checked', className: 'nowrap', wideOnly: true, cell: p => (p.last_checked ? <When at={p.last_checked} as="ago" /> : '—') },
          ]} />
      )}
    </div>
  );
}

/** The gateway's keys at a vendor, where there are several, or where one of them is left alone: what the vendor said of each. */
function Keys({ of: { keys } }: { of: ProviderHealth }) {
  if (keys.length < 2 && !keys.some(k => k.left_alone)) return null;
  return (
    <ul className="plain-list small">
      {keys.map(k => (
        <li key={k.name}>
          <span className="mono">{k.name}</span> <span className={`badge ${badgeOf(k).tone}`}>{badgeOf(k).text}</span>
          {k.left_alone && <span className="muted"> {leftAloneText(k.left_alone)}</span>}
        </li>
      ))}
    </ul>
  );
}
