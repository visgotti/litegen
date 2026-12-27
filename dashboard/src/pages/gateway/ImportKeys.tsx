import { useState, type FormEvent } from 'react';
import type { ImportProviderKeysRequest, ImportProviderKeysResponse, ImportedProviderKey, ProviderCatalogEntry } from '@litegen/sdk';
import ErrorBanner from '../../components/ErrorBanner';
import Field from '../../components/Field';
import Modal from '../../components/Modal';
import { keyTargets } from '../../components/provider-config';
import { useAction } from '../../hooks/useAction';
import { client } from '../../sdk-client';

type Status = ImportedProviderKey['status'];

/** What became of a key: as a preview says it, once done, and its badge. */
const SAID: Record<Status, [preview: string, done: string, tone: string]> = {
  imported: ['will be imported', 'imported', 'healthy'],
  replaced: ['will replace the stored key', 'replaced the stored key', 'healthy'],
  unchanged: ['already stored', 'already stored', ''],
  kept: ['the stored key stays', 'the stored key stayed', ''],
  incomplete: ['incomplete', 'incomplete', 'pending'],
  refused: ['refused by its vendor', 'refused by its vendor', 'unhealthy'],
};
const stores = (k: ImportedProviderKey) => k.status === 'imported' || k.status === 'replaced';
const count = (n: number, what: string) => `${n} ${what}${n === 1 ? '' : 's'}`;

/** Copies provider keys from a file on the gateway's own disk into its database: what it would do first, then the doing. No key is ever shown. */
export default function ImportKeys({ catalog, onImported, onClose }: { catalog: readonly ProviderCatalogEntry[]; onImported: () => void; onClose: () => void }) {
  const [file, setFile] = useState('');
  const [check, setCheck] = useState(true);
  const [overwrite, setOverwrite] = useState(false);
  // What a variable holds whose name doesn't say.
  const [variables, setVariables] = useState<Record<string, string>>({});
  const [skipped, setSkipped] = useState<ReadonlySet<string>>(new Set());
  const [answer, setAnswer] = useState<{ asked: string; said: ImportProviderKeysResponse } | null>(null);
  const ask = useAction();

  const choices: ImportProviderKeysRequest = { file: file.trim() || undefined, check, overwrite, variables };
  const asked = JSON.stringify(choices);
  const said = answer?.said;
  const found = said?.data ?? [];
  const picked = found.filter(k => stores(k) && !skipped.has(k.provider)).map(k => k.provider);
  // A preview speaks for the choices it was asked with, and no others.
  const stale = !!said?.dry_run && answer?.asked !== asked;

  const send = (more: ImportProviderKeysRequest) => ask.run(async () => {
    setAnswer(null);
    setAnswer({ asked, said: await client.admin.providers.importKeys({ ...choices, ...more }) });
  });
  const preview = (e: FormEvent) => {
    e.preventDefault();
    setSkipped(new Set());
    void send({ dry_run: true });
  };
  const run = async () => {
    await send({ dry_run: false, providers: picked });
    // The keys go in one by one: some may be stored though a later one failed.
    onImported();
  };
  const map = (name: string, target: string) => setVariables(now => {
    const next = { ...now, [name]: target };
    if (!target) delete next[name];
    return next;
  });
  const pick = (provider: string) => setSkipped(now => {
    const next = new Set(now);
    if (!next.delete(provider)) next.add(provider);
    return next;
  });

  return (
    <Modal title="Import provider keys from a file" testid="gateway-import" width={760} onClose={onClose}>
      <form className="form-stack" onSubmit={preview}>
        <p className="mg-hint">
          litegen reads the file on its own server and stores the keys encrypted; no key is ever shown. Only a file listed in <code>provider_key_files</code> can be read.
        </p>
        <Field label="File on the server">
          <input className="input" data-autofocus placeholder="may be left out when one file is listed" data-testid="gateway-import-file" value={file} onChange={e => setFile(e.target.value)} />
        </Field>
        <label className="toggle-row">
          <input type="checkbox" data-testid="gateway-import-check" checked={check} onChange={e => setCheck(e.target.checked)} />
          Show each key to its vendor first, and store none that is refused (check)
        </label>
        <label className="toggle-row">
          <input type="checkbox" data-testid="gateway-import-overwrite" checked={overwrite} onChange={e => setOverwrite(e.target.checked)} />
          Replace another key that is already stored (overwrite)
        </label>
        {said && [...new Set([...said.unmatched, ...Object.keys(variables)])].map(name => (
          <Field key={name} label={<>What does <code>{name}</code> hold?</>}>
            <select className="input" data-testid={`gateway-import-map-${name}`} value={variables[name] ?? ''} onChange={e => map(name, e.target.value)}>
              <option value="">Nothing to import</option>
              {keyTargets(catalog).map(t => <option key={t} value={t}>{t}</option>)}
            </select>
          </Field>
        ))}
        <ErrorBanner error={ask.error} testid="gateway-import-error" />
        <div className="row-actions">
          <button type="submit" className={said && !stale ? 'btn btn-secondary' : 'btn btn-primary'} data-testid="gateway-import-preview" disabled={ask.busy}>
            {ask.busy ? 'Reading…' : said ? 'Preview again' : 'Preview'}
          </button>
          <button type="button" className="btn btn-secondary" onClick={onClose}>Close</button>
        </div>
      </form>

      {said && (
        <section className="page-section" data-testid="gateway-import-result" aria-live="polite">
          <h4>{said.dry_run ? 'What an import would do. Nothing is stored yet.' : `${count(found.filter(stores).length, 'key')} stored`}</h4>
          <p className="mg-muted mg-small">
            <code>{said.file}</code>
            {said.other_variables > 0 && ` · ${count(said.other_variables, 'other variable')}`}
            {said.unreadable_lines > 0 && ` · ${count(said.unreadable_lines, 'line')} could not be read`}
          </p>
          {said.warnings.map(w => <p key={w} className="notice notice-warn">{w}</p>)}
          <div className="table-container">
            <table>
              <thead><tr>{said.dry_run && <th>Import</th>}<th>Provider</th><th>Key</th><th>From</th><th>Outcome</th></tr></thead>
              <tbody>
                {found.map(k => {
                  const [will, did, tone] = SAID[k.status];
                  return (
                    <tr key={k.provider} data-testid={`gateway-import-row-${k.provider}`}>
                      {said.dry_run && (
                        <td><input type="checkbox" aria-label={`Import ${k.provider}`} data-testid={`gateway-import-pick-${k.provider}`} disabled={!stores(k)} checked={picked.includes(k.provider)} onChange={() => pick(k.provider)} /></td>
                      )}
                      <td className="mg-mono">{k.provider}</td>
                      <td className="mg-mono">{k.key_hint ?? '—'}</td>
                      <td className="mg-mono">{k.variables.join(', ')}</td>
                      <td>
                        <span className={`badge ${tone}`}>{said.dry_run ? will : did}</span>
                        {[k.detail, k.vendor?.message].filter(Boolean).map(line => <div key={line} className="mg-muted mg-small">{line}</div>)}
                      </td>
                    </tr>
                  );
                })}
                {found.length === 0 && <tr><td colSpan={5} className="empty-row">The file holds no provider key litegen knows by name</td></tr>}
              </tbody>
            </table>
          </div>
          {said.dry_run && (
            <div className="row-actions">
              <button type="button" className="btn btn-primary" data-testid="gateway-import-run" disabled={ask.busy || stale || picked.length === 0} onClick={() => void run()}>Import {count(picked.length, 'key')}</button>
              {stale && <span className="mg-muted">Preview again to see what these choices would do.</span>}
            </div>
          )}
        </section>
      )}
    </Modal>
  );
}
