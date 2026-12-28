import { useState, type FormEvent } from 'react';
import { useSearchParams } from 'react-router-dom';
import type { ProviderCatalogEntry, ProviderConfigView, VendorKeyCheck } from '@litegen/sdk';
import ErrorBanner from '../../components/ErrorBanner';
import Field from '../../components/Field';
import Modal from '../../components/Modal';
import { useConfirm } from '../../components/confirm';
import { TESTS } from '../../components/model-list';
import { mediaName } from '../../components/requests';
import { configFields, isKey, providerFormOf, providerPatchBody } from '../../components/provider-config';
import { standingOf } from '../../components/vendor-check';
import { useAction, type Action } from '../../hooks/useAction';
import { useLoad } from '../../hooks/useLoad';
import { useTestModels } from '../../hooks/useTestModels';
import { useVendorCheck } from '../../hooks/useVendorCheck';
import { client } from '../../sdk-client';
import { gatewaysChecks } from '../health-data';
import ImportKeys from './ImportKeys';

/** The gateway's own config for each vendor: its key and whether the vendor takes it, where it is called, and whether it is in service. */
export default function ProvidersTab() {
  const providers = useLoad('providers', signal => client.admin.providers.list(signal));
  // What each vendor's key is made of.
  const catalog = useLoad('catalog', signal => client.providers.list(signal));
  // What each vendor says of the key it is shown: it takes a while, and the table doesn't wait for it. An import asks
  // anew, and starts the rows afresh: what was said until then was of the keys before.
  const [imports, setImports] = useState(0);
  const health = useLoad(`health:${imports}`, signal => client.health.check(signal));
  const asking = health.loading || health.pending;
  const [params] = useSearchParams();
  const change = useAction();
  const [importing, setImporting] = useState(false);
  const checks = gatewaysChecks(asking ? [] : health.data?.providers ?? []);

  return (
    <>
      <div className="card-head">
        <p className="hint">
          The gateway’s own keys: every organization runs on them that has stored none of its own under Providers. Saved here they are encrypted at rest, and
          only ever shown as their last four characters.
        </p>
        <button type="button" className="btn" data-testid="gateway-import-open" onClick={() => setImporting(true)}>Import keys from a file</button>
      </div>
      <ErrorBanner error={providers.error} testid="gateway-providers-load-error" onRetry={providers.reload} />
      <ErrorBanner error={catalog.error} testid="gateway-catalog-error" onRetry={catalog.reload} />
      <ErrorBanner error={health.error && `The providers could not be asked about their keys. ${health.error}`} testid="gateway-health-error" onRetry={health.reload} />
      <ErrorBanner error={change.error} testid="gateway-providers-error" />
      {providers.loading && <div className="loading">Loading…</div>}
      {providers.data && (
        <div className="table-container">
          <table className="stacks">
            <thead><tr><th>Provider</th><th>Type</th><th>Status</th><th>Source</th><th>Key</th><th className="wide-only">API base</th><th>Actions</th></tr></thead>
            <tbody>
              {providers.data.map(p => (
                <ProviderRow key={`${p.name}:${imports}`} view={p} catalog={catalog.data} asOpened={checks.get(p.name)} opening={asking} wanted={imports === 0 && params.get('open') === p.name} change={change} onChange={providers.reload} />
              ))}
            </tbody>
          </table>
        </div>
      )}
      {importing && <ImportKeys catalog={catalog.data ?? []} onImported={() => { setImports(n => n + 1); providers.reload(); }} onClose={() => setImporting(false)} />}
    </>
  );
}

function ProviderRow({ view, catalog, asOpened, opening, wanted, change, onChange }: {
  view: ProviderConfigView;
  catalog: readonly ProviderCatalogEntry[] | undefined;
  /** What the vendor said when all of them were asked, once it has. */
  asOpened: VendorKeyCheck | undefined;
  /** They are being asked. */
  opening: boolean;
  /** Somebody came here to store this one's key. */
  wanted: boolean;
  change: Action;
  onChange: () => void;
}) {
  const { name, active, has_secret, source } = view;
  const check = useVendorCheck(() => client.admin.providers.check(name));
  const tests = useTestModels(onChange);
  const confirm = useConfirm();
  const [editing, setEditing] = useState(wanted);
  // It is another key's since: what was said as the page opened was of the one there was then.
  const [another, setAnother] = useState(false);
  const says = check.said ?? (another ? undefined : asOpened);
  const asking = check.asking || (opening && active && has_secret && !says);
  const { text, tone } = standingOf(view, says);
  const about = tests.error || check.error || (name === TESTS ? 'Test models: free, no key needed' : says?.message);

  const saved = (now: ProviderConfigView | null) => {
    setEditing(false);
    if (!now) return;
    setAnother(true);
    onChange();
    if (now.has_secret) void check.ask();
    else check.forget();
  };
  const reset = async () => {
    const yes = await confirm({
      title: `Reset ${name} to the config file?`,
      body: 'What was set here is deleted, a key stored here included. What the environment or litegen.yaml says applies again, or nothing where they say nothing.',
      action: 'Reset provider',
    });
    if (yes) void change.run(async () => saved(await client.admin.providers.reset(name)), { done: `${name} reset to the config` });
  };
  return (
    <tr data-testid={`gateway-provider-${name}`}>
      <td><strong>{name}</strong></td>
      <td data-head="Type">{view.modalities.map(mediaName).join(', ')}</td>
      <td data-head="Status">
        <span className={`badge ${asking ? '' : tone}`} data-testid={`gateway-provider-status-${name}`}>{asking ? 'asking…' : text}</span>
        {!asking && about && <div className="muted small">{about}</div>}
      </td>
      <td data-head="Source">{source}</td>
      <td className="mono" data-head="Key" data-testid={`gateway-provider-hint-${name}`}>{view.key_hint ?? '—'}</td>
      <td className="wide-only" data-head="API base">{view.api_base ? <code>{view.api_base}</code> : 'default'}</td>
      <td className="acts">
        <div className="row-actions">
          {name === TESTS ? (
            <button type="button" className="btn btn-small" data-testid="gateway-provider-tests" disabled={tests.busy} onClick={() => void tests.turn(!active)}>{active ? 'Turn off' : 'Turn on'}</button>
          ) : (
            <button type="button" className="btn btn-small" data-testid={`gateway-provider-edit-${name}`} disabled={!catalog} onClick={() => setEditing(true)}>Configure</button>
          )}
          {has_secret && (
            <button type="button" className="btn btn-small" data-testid={`gateway-provider-check-${name}`} title={`Ask ${name} whether it takes this key`} disabled={asking} onClick={() => void check.ask()}>Check</button>
          )}
          {source === 'runtime' && (
            <button type="button" className="btn btn-danger btn-small" data-testid={`gateway-provider-reset-${name}`} disabled={change.busy} onClick={() => void reset()}>Reset</button>
          )}
        </div>
        {editing && catalog && name !== TESTS && <ProviderForm of={view} catalog={catalog} onDone={saved} />}
      </td>
    </tr>
  );
}

/** One vendor's config. A save sends what the form changed, and nothing else. */
function ProviderForm({ of: view, catalog, onDone }: {
  of: ProviderConfigView;
  catalog: readonly ProviderCatalogEntry[];
  /** With the config as it is after a save; null where nothing was saved. */
  onDone: (saved: ProviderConfigView | null) => void;
}) {
  const fields = configFields(catalog, view.name);
  const [shown] = useState(() => providerFormOf(view, fields));
  const [form, setForm] = useState(shown);
  const save = useAction();

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    const changes = providerPatchBody(view, shown, form);
    if (Object.keys(changes).length === 0) return onDone(null);
    let now = view;
    if (await save.run(async () => { now = await client.admin.providers.patch(view.name, changes); }, { done: `${view.name} saved` })) onDone(now);
  };

  return (
    <Modal title={`Configure ${view.name}`} testid="gateway-provider-form" onClose={() => onDone(null)}>
      <form className="form-stack" onSubmit={submit}>
        {fields.map((f, i) => (
          <Field key={f.key} label={<>{f.label}{f.optional && ' (optional)'}</>}>
            <input className="input" type={f.secret ? 'password' : 'text'} autoComplete="off" data-autofocus={i === 0 || undefined} data-testid={`gateway-provider-${f.key}`}
              placeholder={isKey(f.key) && view.has_secret ? `unchanged (${view.key_hint ?? 'stored'})` : undefined}
              value={form.values[f.key]} onChange={e => setForm({ ...form, values: { ...form.values, [f.key]: e.target.value } })} />
          </Field>
        ))}
        <Field label="API base">
          <input className="input" placeholder="the config file’s, else the provider’s own" data-testid="gateway-provider-base" value={form.apiBase} onChange={e => setForm({ ...form, apiBase: e.target.value })} />
        </Field>
        <label className="toggle-row">
          <input type="checkbox" checked={form.enabled} data-testid="gateway-provider-enabled" onChange={e => setForm({ ...form, enabled: e.target.checked })} />
          In service (off is off for every organization, one with a key of its own included)
        </label>
        <ErrorBanner error={save.error} testid="gateway-provider-error" />
        <div className="row-actions">
          <button type="submit" className="btn btn-primary" data-testid="gateway-provider-save" disabled={save.busy}>Save</button>
          <button type="button" className="btn" onClick={() => onDone(null)}>Cancel</button>
        </div>
      </form>
    </Modal>
  );
}
