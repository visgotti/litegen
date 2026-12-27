import { useState, type FormEvent } from 'react';
import type { RouteSpec, RoutesDocument } from '@litegen/sdk';
import ErrorBanner from '../../components/ErrorBanner';
import { useConfirm } from '../../components/confirm';
import { same } from '../../components/over-newest';
import { errorText } from '../../errors';
import { useAction } from '../../hooks/useAction';
import { useLoad, type Loaded } from '../../hooks/useLoad';
import { client } from '../../sdk-client';

const laidOut = (routes: RouteSpec[]) => JSON.stringify(routes, null, 2);

/** What a route looks like: OpenAI first, and fal's copy of the model when OpenAI fails. */
const EXAMPLE = laidOut([{ model: 'openai/gpt-image-2.6-flare', strategy: 'fallback', deployments: [{ provider: 'openai' }, { provider: 'fal', model: 'fal/gpt-image-2.6-flare' }] }]);
const DOCS_URL = 'https://github.com/visgotti/litegen/blob/main/docs/gateway-settings.md#model-routes';

/** Which deployments a model's requests go to, and in what order. */
export default function RoutesTab() {
  const routes = useLoad('routes', signal => client.admin.routes.get(signal));
  return (
    <div className="mg-card">
      <div className="mg-card-head">
        <h3 id="routes">Model routes</h3>
        {routes.data && <span className="badge" data-testid="gateway-routes-source">{routes.data.source}</span>}
      </div>
      <p className="mg-hint">
        Fallbacks and load balancing. Each route matches a model id (exact, <code>prefix/*</code> or <code>*</code>) and lists
        deployments; strategy is <code>fallback</code>, <code>weighted_round_robin</code>, <code>lowest_cost</code> or <code>lowest_latency</code>.
        The first matching route wins. <a className="text-link" href={DOCS_URL} target="_blank" rel="noreferrer">Every field of a route</a>
      </p>
      {routes.loading && <div className="mg-muted">Loading…</div>}
      {!routes.data && <ErrorBanner error={routes.error} testid="gateway-routes-error" onRetry={routes.reload} />}
      {routes.data && <RoutesForm routes={routes} stored={routes.data} />}
    </div>
  );
}

function RoutesForm({ routes, stored }: { routes: Loaded<RoutesDocument>; stored: RoutesDocument }) {
  const [draft, setDraft] = useState(() => laidOut(stored.routes));
  const change = useAction();
  const confirm = useConfirm();

  const put = (fn: () => Promise<RoutesDocument>, done: string) => change.run(async () => {
    const now = await fn();
    routes.setData(now);
    setDraft(laidOut(now.routes));
  }, { done });
  const save = async (e: FormEvent) => {
    e.preventDefault();
    let typed: RouteSpec[];
    try {
      typed = JSON.parse(draft) as RouteSpec[];
    } catch (err) {
      return change.setError(`Routes JSON does not parse: ${errorText(err)}`);
    }
    // Two changes of one text can't be told apart, as those of a form's fields can.
    let now = stored;
    if (!await change.run(async () => { now = await client.admin.routes.get(); })) return;
    const mine = same(now.routes, stored.routes) || same(now.routes, typed) || await confirm({
      title: 'Replace the routes saved meanwhile?',
      body: 'Somebody saved other routes since this page read them. Yours take their place, and theirs are gone. To see them first, copy what you typed and reload the page.',
      action: 'Replace routes',
    });
    if (mine) void put(() => client.admin.routes.replace(typed), 'Routes saved');
  };
  const reset = async () => {
    const yes = await confirm({
      title: 'Reset the routes to the config file?',
      body: 'The routes set here are deleted, and the ones in litegen.yaml apply to the next request.',
      action: 'Reset routes',
    });
    if (yes) void put(() => client.admin.routes.reset(), 'Routes reset to the config');
  };

  return (
    <form onSubmit={e => void save(e)}>
      <textarea className="input mg-code" aria-labelledby="routes" spellCheck={false} readOnly={change.busy} value={draft} data-testid="gateway-routes-json" onChange={e => setDraft(e.target.value)} />
      <ErrorBanner error={change.error} testid="gateway-routes-error" />
      <div className="mg-actions">
        <button type="submit" className="btn btn-primary" data-testid="gateway-routes-save" disabled={change.busy}>Save routes</button>
        {/^\s*(\[\s*\])?\s*$/.test(draft) && (
          <button type="button" className="btn btn-secondary" data-testid="gateway-routes-example" onClick={() => setDraft(EXAMPLE)}>Insert an example</button>
        )}
        {stored.source === 'runtime' && (
          <button type="button" className="btn btn-danger" data-testid="gateway-routes-reset" disabled={change.busy} onClick={() => void reset()}>Reset to config</button>
        )}
      </div>
    </form>
  );
}
