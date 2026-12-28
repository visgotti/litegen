import Card from '../components/Card';
import ErrorBanner from '../components/ErrorBanner';
import { KeyLink } from '../components/ModelUse';
import { useCan } from '../components/useCan';
import { useTestModels } from '../hooks/useTestModels';

/** What a new gateway needs first, where none of its models can be used yet. */
export default function NoneUsable({ onChange }: {
  /** Some can be used now. */
  onChange: () => void;
}) {
  const can = useCan();
  const tests = useTestModels(onChange);
  return (
    <Card title="No model can be used yet" testid="playground-none" about="Each runs on its provider’s own key, and there is none here yet.">
      <div className="row-actions">
        <KeyLink button>Add a provider’s key</KeyLink>
        {can('system:config') && (
          <button type="button" className="btn" data-testid="playground-tests-on" disabled={tests.busy} onClick={() => void tests.turn(true)}>
            Turn on the test models: free, no key needed
          </button>
        )}
      </div>
      <ErrorBanner error={tests.error} testid="playground-tests-error" />
    </Card>
  );
}
