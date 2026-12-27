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
    <section className="card" data-testid="playground-none">
      <h3 className="card-title">No model can be used yet</h3>
      <p className="pg-none-why">Each runs on its provider&apos;s own key, and there is none here yet.</p>
      <div className="row-actions">
        <KeyLink button>Add a provider key</KeyLink>
        {can('system:config') && (
          <button type="button" className="btn btn-secondary" data-testid="playground-tests-on" disabled={tests.busy} onClick={() => void tests.turn(true)}>
            Turn on the test models: free, no key needed
          </button>
        )}
      </div>
      <ErrorBanner error={tests.error} testid="playground-tests-error" />
    </section>
  );
}
