import { useMemo, useState } from 'react';
import { Link, useSearchParams } from 'react-router-dom';
import type { ModelInfo } from '@litegen/sdk';
import AppModelAccessCard from '../components/AppModelAccessCard';
import ErrorBanner from '../components/ErrorBanner';
import ModelDetail from '../components/ModelDetail';
import ProviderSection from '../components/ProviderSection';
import { allows, ticked, withMode } from '../components/model-pool';
import { namedModels } from '../components/limits';
import { useCan } from '../components/useCan';
import { useTenant } from '../context/tenant';
import { codeOf } from '../errors';
import { useLoad } from '../hooks/useLoad';
import { usePool } from '../hooks/usePool';
import { readOrgCap } from '../org-cap';
import { client } from '../sdk-client';
import '../management.css';

/** The vendors an organization runs on: its own keys for them, and which models it and its application may use. */
export default function Providers() {
  const { activeOrg, activeApp, apps } = useTenant();
  const org = activeOrg!; // a person's page: they act in one
  const can = useCan();
  // Every model served, not only the allowed ones: this page is where the others are allowed again.
  const models = useLoad('models', signal => client.models.list({ all: true }, signal));
  const providers = useLoad('providers', signal => client.providers.list(signal));
  const keys = useLoad('provider-keys', signal => client.orgs.providerCredentials.list(org, signal));
  // The gateway's operator may let the organization use fewer, whatever is ticked here.
  const operators = useLoad('org-cap', readOrgCap);
  const only = operators.data?.allowed_models;
  const pool = useLoad('pool', signal => client.orgs.allowedModels.get(org, signal));
  const { pool: now, changed, change, busy, error: saveError, save, discard } = usePool(pool, {
    read: () => client.orgs.allowedModels.get(org),
    send: async picked => {
      // One of them may be gone from the gateway since this page was opened, and
      // would have the whole list refused: then those that are left are saved. So
      // are those the organization has: one may only be switched off for now.
      for (let left = picked.models, tries = 3; ; tries--) {
        try {
          const stored = await client.orgs.allowedModels.set(org, { ...picked, models: left });
          if (left !== picked.models) models.reload();
          return stored;
        } catch (e) {
          if (codeOf(e) !== 'unknown_model' || tries === 0) throw e;
          const served = new Set((await client.models.list({ all: true })).map(m => m.id));
          left = left.filter(id => served.has(id) || pool.data?.models.includes(id));
        }
      }
    },
    done: 'Allowed models saved',
  });
  const [params] = useSearchParams();
  const [filter, setFilter] = useState('');
  const [detail, setDetail] = useState<ModelInfo | null>(null);

  const every = useMemo(() => models.data?.map(m => m.id) ?? [], [models.data]);
  const mayChange = can('org:write') && !busy;
  const allowed = now ? every.filter(id => allows(now, id) && (only?.includes(id) ?? true)).length : 0;

  const q = filter.trim().toLowerCase();
  const own = new Map(keys.data?.map(k => [k.provider, k]));
  // Those with a key of its own come first, as they were when the page was opened: one that gets a key now stays where its form is.
  const [ownAtFirst, setOwnAtFirst] = useState<ReadonlySet<string>>();
  if (keys.data && !ownAtFirst) setOwnAtFirst(new Set(own.keys()));
  const sections = (providers.data ?? [])
    .map(p => ({ p, models: (models.data ?? []).filter(m => m.provider === p.name) }))
    .map(s => ({ ...s, serves: s.models.some(m => m.is_available), models: s.p.name.includes(q) ? s.models : s.models.filter(m => m.id.toLowerCase().includes(q)) }))
    .filter(s => !q || s.p.name.includes(q) || s.models.length > 0)
    .sort((a, b) => Number(ownAtFirst?.has(b.p.name) ?? false) - Number(ownAtFirst?.has(a.p.name) ?? false) || a.p.name.localeCompare(b.p.name));
  const settled = (l: { data: unknown; error: string }) => l.data !== undefined || l.error !== '';
  const app = apps.find(a => a.id === activeApp);

  return (
    <div>
      <h2 className="page-title">Providers</h2>
      <p className="mg-hint" data-testid="providers-whose">
        The keys here are your organization&apos;s own: it pays their vendors itself. A provider without one runs on the gateway&apos;s key, where the gateway has one
        {can('system:config') && <> (<Link className="text-link" to="/gateway?tab=providers">Gateway → Providers</Link>)</>}.
      </p>
      <ErrorBanner error={providers.error} testid="providers-error" onRetry={providers.reload} />
      <ErrorBanner error={models.error} testid="provider-models-error" onRetry={models.reload} />
      <ErrorBanner error={keys.error} testid="provider-keys-error" onRetry={keys.reload} />
      <ErrorBanner error={operators.error} testid="pool-operators-error" onRetry={operators.reload} />

      <section className="mg-card" data-testid="pool">
        <div className="mg-card-head"><h3>Models this organization may use</h3></div>
        <ErrorBanner error={pool.error} testid="pool-error" onRetry={pool.reload} />
        {pool.loading && <div className="mg-muted">Loading…</div>}
        {now && (
          <>
            <div role="radiogroup" aria-label="Models this organization may use" className="form-stack">
              <label className="toggle-row">
                <input type="radio" name="pool-mode" data-testid="pool-mode-all" checked={now.mode === 'all'} disabled={!mayChange} onChange={() => change(withMode(now, 'all', every))} />
                Every model, those added later included
              </label>
              <label className="toggle-row">
                <input type="radio" name="pool-mode" data-testid="pool-mode-select" checked={now.mode === 'select'} disabled={!mayChange || !models.data} onChange={() => change(withMode(now, 'select', every))} />
                Only the models ticked below
              </label>
            </div>
            {models.data && operators.data !== undefined && (
              <p className="mg-hint" data-testid="pool-summary">
                {now.mode === 'all' && !only ? `Every model may be used: ${every.length} today.` : `${allowed} of ${every.length} models may be used.`}
                {now.mode === 'select' && ' One added later may not, until it is ticked.'}
              </p>
            )}
            {only && (
              <p className="note-warn" data-testid="pool-operators">This gateway lets your organization use {only.length > 0 && 'only '}{namedModels(only)}, whatever is ticked here.</p>
            )}
            {now.mode === 'select' && now.models.length === 0 && (
              <p className="note-warn" data-testid="pool-none">No model is ticked: every generation of this organization is refused.</p>
            )}
            {now.mode === 'select' && mayChange && (
              <div className="row-actions">
                <button type="button" className="btn btn-secondary btn-small" data-testid="pool-tick-all" onClick={() => change(ticked(now, every, true))}>Tick every model</button>
                <button type="button" className="btn btn-secondary btn-small" data-testid="pool-tick-none" onClick={() => change({ mode: 'select', models: [] })}>Untick every model</button>
              </div>
            )}
          </>
        )}
      </section>

      <input className="input provider-filter" type="search" placeholder="Filter providers and models" aria-label="Filter providers and models" data-testid="provider-filter" value={filter} onChange={e => setFilter(e.target.value)} />
      {!(settled(providers) && settled(models) && settled(keys)) ? <div className="loading">Loading providers…</div> : sections.map(s => (
        <ProviderSection key={s.p.name} org={org} provider={s.p} models={s.models} serves={s.serves} own={own.get(s.p.name)} pool={now} only={only} forceOpen={q !== ''} wanted={params.get('open') === s.p.name}
          onTick={now && mayChange ? (ids, on) => change(ticked(now, ids, on)) : undefined}
          onOpenModel={setDetail} onKeyChange={() => { keys.reload(); models.reload(); }} />
      ))}
      {providers.data?.length === 0 && <div className="mg-muted">No providers.</div>}

      {app && pool.data && models.data && <AppModelAccessCard appId={app.id} name={app.name} orgModels={every.filter(id => allows(pool.data!, id))} />}

      {now && changed && (
        <div className="save-bar" data-testid="pool-unsaved">
          <ErrorBanner error={saveError} testid="pool-save-error" />
          <div className="row-actions">
            <span>The allowed models are not saved yet.</span>
            <button type="button" className="btn btn-primary" data-testid="pool-save" disabled={busy} onClick={save}>{busy ? 'Saving…' : 'Save models'}</button>
            <button type="button" className="btn btn-secondary" data-testid="pool-discard" disabled={busy} onClick={discard}>Discard</button>
          </div>
        </div>
      )}
      {detail && <ModelDetail model={detail} onClose={() => setDetail(null)} />}
    </div>
  );
}
