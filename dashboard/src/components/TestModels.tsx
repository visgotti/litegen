import { useTestModels } from '../hooks/useTestModels';
import ErrorBanner from './ErrorBanner';
import { useCan } from './useCan';

/** What stands in the place of a key for the test models, which need none: what they are, and for the gateway's operator the switch. */
export default function TestModels({ on, onChange }: { on: boolean; onChange: () => void }) {
  const can = useCan();
  const tests = useTestModels(onChange);
  return (
    <div className="nested provider-key" data-testid="provider-tests">
      <p className="mg-muted">
        Test models: they answer with something made up, cost nothing and ask no vendor, so they need no key. {on ? 'They are on.' : 'They are off.'}
        {!can('system:config') && ' Whoever runs this gateway turns them on and off.'}
      </p>
      <ErrorBanner error={tests.error} testid="provider-tests-error" />
      {can('system:config') && (
        <button type="button" className="btn btn-secondary btn-small" data-testid="provider-tests-turn" disabled={tests.busy} onClick={() => void tests.turn(!on)}>{on ? 'Turn them off, for everybody' : 'Turn them on'}</button>
      )}
    </div>
  );
}
