import { useEffect, type ReactNode } from 'react';
import { Link } from 'react-router-dom';
import { useTenant } from '../context/tenant';
import { useLoad } from '../hooks/useLoad';
import { useModels } from '../hooks/useModels';
import { client } from '../sdk-client';
import AddressNotice from './AddressNotice';
import CodeSamples from './CodeSamples';
import ErrorBanner from './ErrorBanner';
import { KeyLink } from './ModelUse';
import { TESTS } from './model-list';
import { useCan } from './useCan';

const LOOK_AGAIN_MS = 5000;

/**
 * What to do first, at the top of Overview, until the application has had a
 * request: a vendor's key, an API key and the request itself, each ticked off
 * once it is done. Whoever can't make a request is shown nothing.
 */
export default function GetStarted({ requests, onFirst }: {
  /** What the page counts in its own span of time; undefined until it knows. */
  requests: number | undefined;
  /** The first request came through while this was open. */
  onFirst: () => void;
}) {
  const can = useCan();
  const asks = requests === 0 && can('generation:create');
  // A year is as far back as the gateway counts. Asked again while there is none: the first may come from a terminal beside this page.
  const ever = useLoad(asks ? 'ever' : null, async signal => (await client.stats.get({ days: 365 }, signal)).total_requests, n => (n === 0 ? LOOK_AGAIN_MS : undefined));
  const first = (ever.data ?? 0) > 0;
  useEffect(() => { if (first) onFirst(); }, [first, onFirst]);
  return (
    <>
      <AddressNotice />
      {asks && ever.data === 0 && <Steps />}
    </>
  );
}

function Steps() {
  const { who } = useTenant();
  const can = useCan();
  const models = useModels();
  // One who may make keys is told to; an API key's own holder has one.
  const makesKeys = can('key:write:own') || can('key:write:any');
  const keys = useLoad(makesKeys ? 'keys' : null, signal => client.keys.list(signal));
  const storesVendorKeys = can('provider_cred:write') || can('system:config');
  const usable = models.data?.filter(m => m.is_available) ?? [];
  const vendors = [...new Set(usable.map(m => m.provider))].filter(name => name !== TESTS).sort();

  const steps: Array<{ id: string; done: boolean; title: string; body: ReactNode }> = [];
  if (storesVendorKeys) {
    steps.push({
      id: 'vendor',
      done: vendors.length > 0,
      title: 'Store a vendor’s key',
      body: vendors.length > 0
        ? <p>{vendors.length === 1 ? `${vendors[0]} is set up.` : `${vendors.slice(0, 3).join(', ')}${vendors.length > 3 ? ` and ${vendors.length - 3} more` : ''} are set up.`}</p>
        : (
          <p>
            Each model runs on its vendor’s key, such as OpenAI’s or fal’s.
            {usable.length > 0 && ' The test models need none and cost nothing, so a first try works without.'} <KeyLink>Add a vendor’s key</KeyLink>
          </p>
        ),
    });
  }
  if (makesKeys) {
    steps.push({
      id: 'key',
      done: keys.data?.some(k => k.is_active) ?? false,
      title: 'Make an API key',
      body: <p>Each app that calls LiteGen has one of its own, with its own limits. <Link className="text-link" to="/keys">{keys.data?.length ? 'API keys' : 'Make a key'}</Link></p>,
    });
  }
  steps.push({
    id: 'request',
    done: false,
    title: 'Send a request',
    body: (
      <>
        <p>
          {who?.kind === 'key' ? 'With your key' : 'With a key'} in <code>LITEGEN_API_KEY</code>. Or <Link className="text-link" to="/playground">try a model in the Playground</Link>, with no code.
        </p>
        <CodeSamples models={models} />
      </>
    ),
  });

  return (
    <section className="card get-started" data-testid="get-started">
      <h3 className="card-title">Get started</h3>
      <ErrorBanner error={keys.error} testid="get-started-error" onRetry={keys.reload} />
      <ol>
        {steps.map(({ id, done, title, body }, i) => (
          <li key={id} data-testid={`get-started-${id}`} data-done={done}>
            <span className="step-mark" aria-hidden="true">{done ? '✓' : i + 1}</span>
            <div className="step-body">
              <h4>{title}{done && <span className="said-yes"> done</span>}</h4>
              {body}
            </div>
          </li>
        ))}
      </ol>
    </section>
  );
}
