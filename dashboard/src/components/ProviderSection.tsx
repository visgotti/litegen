import { useId, useState, type FormEvent } from 'react';
import type { ModelInfo, ProviderCatalogEntry, ProviderCredentialInfo } from '@litegen/sdk';
import { useAction } from '../hooks/useAction';
import { useVendorCheck } from '../hooks/useVendorCheck';
import { client } from '../sdk-client';
import ErrorBanner from './ErrorBanner';
import TestModels from './TestModels';
import { useConfirm } from './confirm';
import { neededSetting } from './model-detail';
import { TESTS, priceOf } from './model-list';
import { allows, type ModelPool } from './model-pool';
import { blankRow, keyRows, settingsOf, type KeyRow } from './provider-keys';

interface Props {
  org: string;
  provider: ProviderCatalogEntry;
  /** The models that run on it, of those the page shows. */
  models: ModelInfo[];
  /** Whether any of its models, shown or not, runs for this organization. */
  serves: boolean;
  /** The organization's own key for it, if it stored one. */
  own: ProviderCredentialInfo | undefined;
  /** Which models the organization may use, as the page has it now; undefined while that is not known. */
  pool: ModelPool | undefined;
  /** The only models the gateway's operator lets it use, where they have named some. */
  only?: readonly string[] | null;
  /** Tick or untick models; undefined where there is nothing to tick. */
  onTick?: (ids: string[], on: boolean) => void;
  onOpenModel: (m: ModelInfo) => void;
  onKeyChange: () => void;
  /** Open whatever was clicked: a filter is showing what is inside. */
  forceOpen: boolean;
  /** Somebody came here to store its key: it is open, and the keyboard is in the field. */
  wanted: boolean;
}

/** One vendor: the organization's own key for it, and its models. */
export default function ProviderSection({ org, provider, models, serves, own, pool, only, onTick, onOpenModel, onKeyChange, forceOpen, wanted }: Props) {
  const { name } = provider;
  const [clicked, setClicked] = useState(own !== undefined || wanted);
  const check = useVendorCheck(() => client.orgs.providerCredentials.check(org, name));
  // What the vendor says is the matter with it, once it was asked.
  const wrong = own && (check.said?.verdict === 'refused' ? 'key refused' : check.said?.no_credit ? 'no credit' : undefined);
  const open = clicked || forceOpen;
  const bodyId = useId();
  const ids = models.map(m => m.id);
  const allowed = pool ? ids.filter(id => allows(pool, id) && (only?.includes(id) ?? true)).length : undefined;
  // "Needs key" only where nobody set the vendor up: the gateway's own key serves a vendor too.
  const status = wrong ?? (own ? 'configured' : serves ? 'ready' : models.length > 0 ? (name === TESTS ? 'off' : 'needs key') : '');

  // The organization's own key shows what stands beside it. Of the gateway's, that its other models run says there is one.
  const lacks = (m: ModelInfo) => !m.is_available && !!m.needs_setting && (own ? !own.settings?.[m.needs_setting] : serves);

  return (
    <section className="provider" data-testid={`provider-section-${name}`}>
      <button type="button" className="provider-head" data-testid={`provider-toggle-${name}`} aria-expanded={open} aria-controls={bodyId} onClick={() => setClicked(!open)}>
        <span className={wrong ? 'provider-dot bad' : own || serves ? 'provider-dot on' : 'provider-dot'} aria-hidden="true">●</span>
        <strong>{name}</strong>
        <span className="mg-muted mg-small" data-testid={`provider-status-${name}`}>{status}</span>
        <span className="provider-count">
          {models.length === 0 ? 'no models' : pool === undefined ? `${models.length} models` : pool.mode === 'all' && !only ? `all ${models.length} allowed` : `${allowed}/${models.length} allowed`}
        </span>
        <span aria-hidden="true">{open ? '▾' : '▸'}</span>
      </button>

      {open && (
        <div id={bodyId} className="provider-body">
          {name === TESTS ? <TestModels on={serves} onChange={onKeyChange} />
            : <VendorKey org={org} provider={provider} own={own} check={check} wanted={wanted} onChange={onKeyChange} />}
          {models.length === 0 && (
            <div className="mg-muted" data-testid={`provider-no-models-${name}`}>No models run on {name} yet. A gateway admin can add one under Gateway → Models.</div>
          )}
          {onTick && pool?.mode === 'select' && models.length > 1 && (
            <div className="row-actions">
              <button type="button" className="link-button" data-testid={`provider-models-all-${name}`} onClick={() => onTick(ids, true)}>Allow all {models.length}</button>
              <button type="button" className="link-button" data-testid={`provider-models-none-${name}`} onClick={() => onTick(ids, false)}>Allow none</button>
            </div>
          )}
          {models.map(m => (
            <div key={m.id} className="provider-model">
              <label>
                {pool && (
                  <input type="checkbox" data-testid={`provider-model-enable-${m.id}`} checked={allows(pool, m.id)} disabled={!onTick || pool.mode === 'all'}
                    onChange={e => onTick?.([m.id], e.target.checked)} />
                )}
                <span title={m.id}>{m.name || m.id}</span>
              </label>
              {lacks(m) && <span className="note-warn-inline" data-testid={`provider-model-needs-${m.id}`}>needs: {neededSetting(m, provider)}</span>}
              <span className={`badge ${m.media_type}`}>{m.media_type}</span>
              <span className="mg-muted mg-small">{priceOf(m)?.rate ?? '—'}</span>
              <button type="button" className="btn btn-secondary btn-small" data-testid={`provider-model-open-${m.id}`} aria-label={`Details of ${m.name || m.id}`} onClick={() => onOpenModel(m)}>›</button>
            </div>
          ))}
        </div>
      )}
    </section>
  );
}

/**
 * The organization's own key for the vendor. Saving puts what is typed in place
 * of every key stored, and shows it to the vendor: it is stored whatever that
 * says, since a vendor that can't be asked just now says nothing of the key.
 */
function VendorKey({ org, provider, own, check, wanted, onChange }: {
  org: string;
  provider: ProviderCatalogEntry;
  own: ProviderCredentialInfo | undefined;
  check: ReturnType<typeof useVendorCheck>;
  wanted: boolean;
  onChange: () => void;
}) {
  const { name, fields, settings } = provider;
  const [rows, setRows] = useState<KeyRow[]>([blankRow()]);
  // What was typed over the stored settings, which a save would otherwise lose with the keys.
  const [typed, setTyped] = useState<Record<string, string>>({});
  const beside = { ...own?.settings, ...typed };
  const [missing, setMissing] = useState<ReadonlySet<string>>(new Set());
  const change = useAction();
  const confirm = useConfirm();
  const setRow = (i: number, patch: Partial<KeyRow>) => setRows(rs => rs.map((r, at) => (at === i ? { ...r, ...patch } : r)));

  const save = async (e: FormEvent) => {
    e.preventDefault();
    const { entries, error, missing: gaps } = keyRows(fields, rows);
    setMissing(gaps);
    if (!entries) return change.setError(error ?? '');
    if (own) {
      const yes = await confirm({
        title: `Replace your ${name} keys?`,
        body: `What is stored now${own.display_hint ? ` (${own.display_hint})` : ''} is deleted, and calls to ${name} use what you typed from then on.`,
        action: 'Replace keys',
      });
      if (!yes) return;
    }
    const saved = await change.run(() => client.orgs.providerCredentials.create(org, { provider: name, credentials: { ...settingsOf(settings, beside), [provider.pool_field]: entries } }), { done: `${name} key saved` });
    if (!saved) return;
    setRows([blankRow()]);
    setTyped({});
    onChange();
    void check.ask();
  };

  const remove = async () => {
    const yes = await confirm({
      title: `Delete your ${name} keys?`,
      body: `Every key this organization stored for ${name} is deleted. Its models then run on the gateway’s own key, or are refused where it has none.`,
      action: 'Delete keys',
    });
    if (!yes || !await change.run(() => client.orgs.providerCredentials.delete(org, name), { done: `${name} key removed` })) return;
    check.forget();
    onChange();
  };

  return (
    <form className="nested provider-key" onSubmit={save}>
      <div className="provider-key-head">
        <strong>API key (org-wide)</strong>
        {own && (
          <span className="row-actions">
            <code>{own.display_hint ?? 'stored'}</code>
            <button type="button" className="btn btn-secondary btn-small" data-testid={`provider-key-check-${name}`} title={`Ask ${name} whether it takes this key`} disabled={check.asking} onClick={() => void check.ask()}>
              {check.asking ? 'Asking…' : 'Check'}
            </button>
            <button type="button" className="btn btn-danger btn-small" data-testid={`provider-key-delete-${name}`} disabled={change.busy} onClick={() => void remove()}>Delete</button>
          </span>
        )}
      </div>
      {own && check.said && (
        <div className={check.said.no_credit ? 'notice notice-bad' : { accepted: 'notice notice-good', refused: 'notice notice-bad', unknown: 'notice' }[check.said.verdict]} role="status" data-testid={`provider-verdict-${name}`}>
          {check.said.message}
          {check.said.verdict === 'refused' && <div>It is stored all the same. Type the right one below, to put it in its place.</div>}
          {check.said.no_credit && <div>Nothing can be made with it until that account is topped up at {name}.</div>}
        </div>
      )}
      {own && <p className="mg-hint" data-testid={`provider-key-replaces-${name}`}>Saving here replaces every {name} key stored now. To add one, enter them all again.</p>}
      {rows.map((row, i) => (
        <div key={i} className="mg-row">
          {fields.map(f => (
            <label key={f.key}>
              {f.label}{f.optional && ' (optional)'}
              <input className="input" type={f.secret ? 'password' : 'text'} autoComplete="off" autoFocus={wanted && i === 0 && f === fields[0]} data-testid={`provider-key-field-${name}-${f.key}-${i}`}
                aria-invalid={missing.has(`${i}:${f.key}`) || undefined} value={row.values[f.key] ?? ''} onChange={e => setRow(i, { values: { ...row.values, [f.key]: e.target.value } })} />
            </label>
          ))}
          <label title="With several keys, each takes calls in proportion to its weight">
            Weight
            <input className="input provider-weight" inputMode="numeric" value={row.weight} onChange={e => setRow(i, { weight: e.target.value })} />
          </label>
          {rows.length > 1 && (
            <button type="button" className="btn btn-secondary" aria-label={`Remove key ${i + 1}`} onClick={() => { setRows(rs => rs.filter((_, at) => at !== i)); setMissing(new Set()); }}>×</button>
          )}
        </div>
      ))}
      {settings.length > 0 && (
        <div className="mg-row">
          {settings.map(f => (
            <label key={f.key}>
              {f.label}{f.optional && ' (optional)'}
              <input className="input" autoComplete="off" data-testid={`provider-key-setting-${name}-${f.key}`} value={beside[f.key] ?? ''} onChange={e => setTyped({ ...typed, [f.key]: e.target.value })} />
            </label>
          ))}
        </div>
      )}
      <ErrorBanner error={change.error || check.error} testid={`provider-key-error-${name}`} />
      <div className="row-actions">
        <button type="button" className="btn btn-secondary" onClick={() => setRows(rs => [...rs, blankRow()])}>+ Another key</button>
        <button type="submit" className="btn btn-primary" data-testid={`provider-key-save-${name}`} disabled={change.busy}>{rows.length > 1 ? 'Save keys' : 'Save key'}</button>
      </div>
    </form>
  );
}
