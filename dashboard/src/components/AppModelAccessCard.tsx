import { useLoad } from '../hooks/useLoad';
import { usePool } from '../hooks/usePool';
import { client } from '../sdk-client';
import ErrorBanner from './ErrorBanner';
import ModelChecklist from './ModelChecklist';

/** Which of its organization's models an application's API keys may call. */
export default function AppModelAccessCard({ appId, name, orgModels }: {
  appId: string;
  name: string;
  /** The models the organization may use. */
  orgModels: readonly string[];
}) {
  const access = useLoad('app-models', signal => client.apps.allowedModels.get(appId, signal));
  const { pool: now, changed, change, busy, error, save, discard } = usePool(access, {
    read: () => client.apps.allowedModels.get(appId),
    send: pool => client.apps.allowedModels.set(appId, { mode: pool.mode, models: pool.mode === 'select' ? pool.models : [] }),
    done: `Models of ${name} saved`,
  });

  return (
    <section className="mg-card" data-testid="app-models">
      <div className="mg-card-head"><h3>Models {name} may use</h3></div>
      <p className="mg-hint">Which of the organization&apos;s models this application&apos;s API keys may call.</p>
      <ErrorBanner error={access.error} testid="app-models-error" onRetry={access.reload} />
      {access.loading && <div className="mg-muted">Loading…</div>}
      {now && (
        <>
          <div role="radiogroup" aria-label={`Models ${name} may use`} className="form-stack">
            <label className="toggle-row">
              <input type="radio" name="app-models" data-testid="app-models-mode-all" checked={now.mode === 'all'} disabled={busy} onChange={() => change({ ...now, mode: 'all' })} />
              Every model the organization may use
            </label>
            <label className="toggle-row">
              <input type="radio" name="app-models" data-testid="app-models-mode-select" checked={now.mode === 'select'} disabled={busy} onChange={() => change({ ...now, mode: 'select' })} />
              Only the ones ticked here
            </label>
          </div>
          {now.mode === 'select' && (
            <>
              {now.models.length === 0 && <p className="note-warn" data-testid="app-models-none">No model is ticked: every generation of {name} is refused.</p>}
              {/* One the organization has stopped allowing stays listed: it has to be unticked before a save is taken. */}
              <ModelChecklist testid="app-model" ids={[...new Set([...orgModels, ...now.models])].sort()} chosen={now.models} disabled={busy}
                onChange={models => change({ mode: 'select', models })} note={id => (orgModels.includes(id) ? undefined : 'not allowed for the organization')} />
            </>
          )}
          <ErrorBanner error={error} testid="app-models-save-error" />
          <div className="mg-actions">
            <button type="button" className="btn btn-primary" data-testid="app-models-save" disabled={busy || !changed} onClick={save}>Save app models</button>
            {changed && <button type="button" className="btn btn-secondary" data-testid="app-models-discard" disabled={busy} onClick={discard}>Discard</button>}
          </div>
        </>
      )}
    </section>
  );
}
