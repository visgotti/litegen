import { useEffect, type ReactNode } from 'react';
import { Link } from 'react-router-dom';
import { useTenant } from '../context/tenant';
import { useLoad } from '../hooks/useLoad';
import { useModels } from '../hooks/useModels';
import { client } from '../sdk-client';
import AddressNotice from './AddressNotice';
import Card from './Card';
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
  const storesProviderKeys = can('provider_cred:write') || can('system:config');
  const usable = models.data?.filter(m => m.is_available) ?? [];
  const providers = [...new Set(usable.map(m => m.provider))].filter(name => name !== TESTS).sort();

  const steps: Array<{ id: string; done: boolean; title: string; body: ReactNode }> = [];
  if (storesProviderKeys) {
    steps.push({
      id: 'vendor',
      done: providers.length > 0,
      title: 'Add a provider’s key',
      body: providers.length > 0
        ? <p>{providers.length === 1 ? `${providers[0]} is set up.` : `${providers.slice(0, 3).join(', ')}${providers.length > 3 ? ` and ${providers.length - 3} more` : ''} are set up.`}</p>
        : (
          <p>
            Each model runs on its provider’s key, such as OpenAI’s or fal’s.
            {usable.length > 0 && ' The test models need none and cost nothing, so a first try works without.'} <KeyLink>Add a provider’s key</KeyLink>
          </p>
        ),
    });
  }
  if (makesKeys) {
    steps.push({
      id: 'key',
      done: keys.data?.some(k => k.is_active) ?? false,
      title: 'Create an API key',
      body: <p>Each app that calls LiteGen has one of its own, with its own limits. <Link to="/keys">{keys.data?.length ? 'API keys' : 'Create a key'}</Link></p>,
    });
  }
  steps.push({
    id: 'request',
    done: false,
    title: 'Send a request',
    body: (
      <>
        <p>
          {who?.kind === 'key' ? 'With your key' : 'With a key'} in <code>LITEGEN_API_KEY</code>. Or <Link to="/playground">try a model in the Playground</Link>, with no code.
        </p>
        <CodeSamples models={models} />
      </>
    ),
  });

  return (
    <Card className="get-started" title="Get started" testid="get-started">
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
    </Card>
  );
}
