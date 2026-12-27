import type { ReactNode } from 'react';
import { Link } from 'react-router-dom';
import type { ModelInfo, ModelSchema } from '@litegen/sdk';
import { useTenant } from '../context/tenant';
import { useApiAddress } from '../hooks/useApiAddress';
import { useLoad } from '../hooks/useLoad';
import { docsUrlOf } from '../playground/params';
import { client } from '../sdk-client';
import CopyButton from './CopyButton';
import ErrorBanner from './ErrorBanner';
import ModelUse from './ModelUse';
import SidePanel from './SidePanel';
import { buildCurl, capabilityLabels, catalogFacts, describePrompt, describeSpec, longPromptPrice, refRoleRows } from './model-detail';
import { priceOf } from './model-list';
import { missingFor } from './permissions';

/** One model in full: what it can do, what it costs, and what a request to it may hold. */
export default function ModelDetail({ model, onClose }: { model: ModelInfo; onClose: () => void }) {
  const schema = useLoad(model.id, signal => client.models.getSchema(model.id, signal));
  const s = schema.data;
  const address = useApiAddress();
  const { who, hosted } = useTenant();
  const mayTry = model.is_available && missingFor({ needs: 'org', perm: 'generation:create' }, who, hosted) === null;

  const caps = capabilityLabels(model.capabilities);
  const facts = catalogFacts(model);
  const sizes = model.capabilities.supported_sizes ?? [];
  // A 3D model has no supported_sizes; output_formats is the analogous fact.
  const formats = model.capabilities.output_formats ?? [];
  const docsUrl = docsUrlOf(s);
  const rules = model.pricing?.variable_pricing?.length ?? 0;
  const longPrompt = longPromptPrice(model);
  const price = priceOf(model);

  return (
    <SidePanel title={model.name || model.id} testid="model-detail-panel" closeTestid="model-detail-close" onClose={onClose}
      actions={mayTry && <Link className="btn btn-primary btn-small" data-testid="model-detail-try" to={`/playground?model=${encodeURIComponent(model.id)}`}>Try in the Playground</Link>}>
      <div className="side-panel-content">
        <p className="mg-mono mg-muted">{model.id}</p>
        <ModelUse model={model} testid="model-detail-needs" onStay={onClose} />
        {docsUrl && <p><a className="text-link" href={docsUrl} target="_blank" rel="noreferrer" data-testid="model-detail-docs">Provider API reference ↗</a></p>}

        <Card title="Capabilities">
          <div className="chips">
            {caps.map(label => <span key={label} className="badge healthy">{label}</span>)}
            {caps.length === 0 && '—'}
          </div>
          <dl className="facts" data-testid={facts.length > 0 ? 'model-detail-facts' : undefined}>
            {sizes.length > 0 && <Fact name="Sizes">{sizes.join(', ')}</Fact>}
            {formats.length > 0 && <Fact name="Formats" testid="model-detail-formats">{formats.join(', ')}</Fact>}
            {facts.map(([label, value]) => <Fact key={label} name={label} testid={`model-detail-fact-${label.toLowerCase().replace(/[^a-z]+/g, '-')}`}>{value}</Fact>)}
          </dl>
        </Card>

        <Card title="Pricing">
          <span data-testid="model-detail-price">{price ? `${price.rate}${price.note && ` · ${price.note}`}, every parameter at its default` : '—'}</span>
          {rules > 0 && <span className="mg-muted"> · the price follows the request ({rules} rule{rules === 1 ? '' : 's'})</span>}
          {longPrompt && <div className="mg-muted" data-testid="model-detail-long-prompt">A long prompt: {longPrompt}</div>}
        </Card>

        <ErrorBanner error={schema.error} testid="model-detail-error" onRetry={schema.reload} />
        {schema.loading && <div className="mg-muted">Loading…</div>}
        {s && <Schema schema={s} />}
        <CopyButton text={buildCurl(address, model, s)} what="the curl command" label="Copy as curl" testid="model-detail-copy-curl" />
      </div>
    </SidePanel>
  );
}

/** What a request to the model may hold, as its schema says. */
function Schema({ schema }: { schema: ModelSchema }) {
  const params = Object.entries((schema.params ?? {}) as Record<string, { kind?: string; [k: string]: unknown }>);
  const roles = refRoleRows(schema);
  const maxTotal = schema.ref_inputs?.max_total;
  const passthrough = schema.extra_allowlist ?? [];
  return (
    <>
      <Card title="Inputs">
        <dl className="facts">
          <Fact name={<code>prompt</code>} testid="model-detail-prompt">{describePrompt(schema)}</Fact>
          {roles.map(r => <Fact key={r.role} name={<>{r.label} <code className="mg-small">{r.role}</code></>} testid={`model-detail-ref-${r.role}`}>{r.rule}</Fact>)}
          {roles.length > 1 && maxTotal != null && <Fact name="Images per request">up to {maxTotal}</Fact>}
        </dl>
      </Card>
      <Card title="Params & allowed values">
        {params.length === 0 && <span className="mg-muted">No tunable params.</span>}
        <dl className="facts">
          {params.map(([name, spec]) => <Fact key={name} name={<code>{name}</code>} testid={`param-${name}`}>{describeSpec(spec)}</Fact>)}
        </dl>
        {passthrough.length > 0 && (
          <p data-testid="model-detail-extra" className="mg-muted mg-small">Provider passthrough (<code>extra</code>): <code>{passthrough.join(', ')}</code></p>
        )}
      </Card>
    </>
  );
}

function Card({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="nested trace-section">
      <h4>{title}</h4>
      {children}
    </section>
  );
}

/** One line of facts. The test id covers its name and its value. */
function Fact({ name, testid, children }: { name: ReactNode; testid?: string; children: ReactNode }) {
  return <div data-testid={testid}><dt>{name}</dt><dd>{children}</dd></div>;
}
