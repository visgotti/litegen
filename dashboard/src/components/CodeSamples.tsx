import { useState } from 'react';
import type { ModelInfo } from '@litegen/sdk';
import { useApiAddress } from '../hooks/useApiAddress';
import type { Loaded } from '../hooks/useLoad';
import { useTestModels } from '../hooks/useTestModels';
import CopyButton from './CopyButton';
import ErrorBanner from './ErrorBanner';
import { KeyLink } from './ModelUse';
import Tabs from './Tabs';
import { EXAMPLE_MODEL, imageSamples, sampleModel, type SampleId } from './code-samples';
import { useCan } from './useCan';

/** A first request to this gateway, to copy: as a command, with LiteGen's SDKs, and with OpenAI's. */
export default function CodeSamples({ models, apiKey }: {
  /** Those whoever is signed in may use here: the request asks for one that runs. */
  models: Loaded<ModelInfo[]>;
  /** A key just made, to stand in the code while it is on screen. */
  apiKey?: string;
}) {
  const address = useApiAddress();
  const can = useCan();
  const tests = useTestModels(models.reload);
  const [id, setId] = useState<SampleId>('curl');
  if (models.loading) return <p className="mg-muted">Loading…</p>;
  const model = sampleModel(models.data);
  const samples = imageSamples({ address, model: model ?? EXAMPLE_MODEL, apiKey });
  const { code, note, guide } = samples.find(s => s.id === id)!;
  return (
    <div className="sample">
      <ErrorBanner error={models.error || tests.error} testid="sample-error" onRetry={models.error ? models.reload : undefined} />
      {models.data && !model && (
        <p className="note-warn" data-testid="sample-no-model">
          No model can run here yet: each needs its vendor&apos;s key. <KeyLink>Add one</KeyLink>
          {can('system:config') && (
            <>, or <button type="button" className="link-button" data-testid="sample-tests-on" disabled={tests.busy} onClick={() => void tests.turn(true)}>turn on the test models</button>, which are free and ask no vendor.</>
          )}
        </p>
      )}
      <div className="sample-head">
        <Tabs pills label="Language" testid="sample-tab" tabs={samples.map(s => ({ value: s.id, label: s.label }))} value={id} onChange={setId} />
        <CopyButton small text={code} what="the code" testid="sample-copy" />
      </div>
      <pre className="sample-code" tabIndex={0} aria-label="The code"><code data-testid="sample-code">{code}</code></pre>
      <p className="mg-hint">
        {note}{guide && <> <a className="text-link" href={guide.href} target="_blank" rel="noreferrer">{guide.label}</a></>}
      </p>
    </div>
  );
}
