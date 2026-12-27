import { useState, type FormEvent } from 'react';
import { useSearchParams } from 'react-router-dom';
import CopyButton from '../components/CopyButton';
import ErrorBanner from '../components/ErrorBanner';
import KeyFields from '../components/KeyFields';
import KeyPanel from '../components/KeyPanel';
import ListHead from '../components/ListHead';
import OwnOnly from '../components/OwnOnly';
import SecretBanner from '../components/SecretBanner';
import Table, { Apart } from '../components/Table';
import Total from '../components/Total';
import When from '../components/When';
import { useCan } from '../components/useCan';
import { dayText } from '../dates';
import { useAction } from '../hooks/useAction';
import { useLoad } from '../hooks/useLoad';
import type { ListedKey } from '../reads';
import { client } from '../sdk-client';
import { NEW_KEY, newKeyBody } from './key-form';
import { KEY_TONE, keysFound } from './key-list';
import { quotaText } from './key-quota';
import { scopeLabel } from './key-scopes';
import '../management.css';

/** How many rows show before one asks for all. */
const FIRST = 50;

interface Secret { secret: string; scopes: string; publicId?: string; rotated?: boolean }

const time = (iso: string | null | undefined) => (iso ? new Date(iso).getTime() : 0);

/** The application's API keys: making them, finding one, and each with what one can do with it in a panel of its own. */
export default function Keys() {
  const can = useCan();
  const everybodys = can('key:read:any');
  const keys = useLoad('keys', signal => client.keys.list(signal) as Promise<ListedKey[]>);
  const [secret, setSecret] = useState<Secret | null>(null);
  const [typed, setTyped] = useState('');
  const [revoked, setRevoked] = useState(false);
  const [all, setAll] = useState(false);

  // The open key is in the address, so that a request, a budget and the audit log can link to it.
  const [params, setParams] = useSearchParams();
  const open = params.get('key');
  const show = (id: string | null) => setParams(id ? { key: id } : {});

  const { shown, hidden } = keysFound(keys.data ?? [], typed, revoked);
  const gone = (keys.data ?? []).filter(k => k.status === 'revoked').length;

  return (
    <div>
      <ListHead title="API Keys" testid="keys" onRefresh={keys.reload} />
      {secret && <SecretBanner {...secret} />}
      {(can('key:write:any') || can('key:write:own')) && <NewKey canGrantAdmin={can('key:write:any')} onMade={made => { setSecret(made); keys.reload(); }} />}

      <OwnOnly all={everybodys} what="API keys" />
      <ErrorBanner error={keys.error} testid="keys-error" onRetry={keys.reload} />
      {keys.loading && <div className="loading">Loading keys…</div>}
      {keys.data && (
        <>
          <div className="mg-row">
            <input className="input find" type="search" placeholder={everybodys ? 'Find by name, id or owner' : 'Find by name or id'} aria-label="Find a key" data-testid="keys-find" value={typed} onChange={e => setTyped(e.target.value)} />
            {gone > 0 && (
              <label className="toggle-row">
                <input type="checkbox" data-testid="keys-revoked" checked={revoked} onChange={e => setRevoked(e.target.checked)} />
                Show the revoked ones ({gone})
              </label>
            )}
          </div>
          <Table testid="keys-table" rows={all ? shown : shown.slice(0, FIRST)} idOf={k => k.id} rowTestid={k => `key-row-${k.id}`} emptyTestid="no-keys-msg"
            empty={keys.data.length === 0 ? 'No API keys created yet' : `No key in use matches.${hidden > 0 ? ` ${hidden} revoked ${hidden === 1 ? 'one does' : 'ones do'}.` : ''}`}
            opens={{ onPress: k => show(k.id), label: k => `Open the key ${k.name}`, testid: k => `key-open-${k.id}` }}
            columns={[
              {
                head: 'Name',
                share: 60,
                sortBy: k => k.name,
                cell: k => (
                  <>
                    <span data-testid={`key-name-${k.id}`} title={k.name}>{k.name}</span>
                    <span className="mg-muted mg-small" data-testid={`key-scopes-${k.id}`}>{scopeLabel(k.scopes) !== k.scopes && `${scopeLabel(k.scopes)} · `}<code>{k.scopes || '—'}</code></span>
                  </>
                ),
              },
              {
                head: 'Key id',
                cell: k => (
                  <Apart className="key-id">
                    <code data-testid={`key-public-id-${k.id}`} title={k.public_id ?? undefined}>{k.public_id ?? `${k.prefix}…`}</code>
                    <CopyButton small text={k.public_id ?? k.prefix} what="the key's id" testid={`key-copy-${k.id}`} />
                  </Apart>
                ),
              },
              everybodys && keys.data.some(k => k.owner) && { head: 'Belongs to', share: 40, sortBy: k => k.owner?.email ?? '', cell: k => <span title={k.owner?.email ?? undefined}>{k.owner?.email ?? <span className="mg-muted">{k.owner ? 'a former member' : 'the organization'}</span>}</span> },
              { head: 'Made', className: 'nowrap', wideOnly: true, sortBy: k => time(k.created_at), cell: k => <time dateTime={k.created_at} title={new Date(k.created_at).toLocaleString()}>{dayText(k.created_at)}</time> },
              { head: 'Last used', className: 'nowrap', sortBy: k => time(k.last_used_at), cell: k => (k.last_used_at ? <When at={k.last_used_at} ago /> : <span className="mg-muted">never</span>) },
              { head: 'Spent', className: 'nowrap', sortBy: k => k.tokens_used, cell: k => <span data-testid={`key-quota-${k.id}`}>{k.token_quota == null ? <Total usd={k.tokens_used} /> : quotaText(k)}</span> },
              {
                head: 'Status',
                className: 'nowrap',
                cell: k => (
                  <>
                    <span className={`badge ${KEY_TONE[k.status]}`} data-testid={`key-status-${k.id}`}>{k.status}</span>
                    {k.status === 'active' && k.expires_at && <div className="mg-muted mg-small">until {dayText(k.expires_at)}</div>}
                  </>
                ),
              },
            ]} />
          {!all && shown.length > FIRST && (
            <p className="mg-actions"><button type="button" className="btn btn-secondary" data-testid="keys-show-all" onClick={() => setAll(true)}>Show all {shown.length.toLocaleString()} keys</button></p>
          )}
        </>
      )}
      {open && keys.data && (
        <KeyPanel key={open} of={keys.data.find(k => k.id === open)} onChange={keys.reload} onClose={() => show(null)}
          onRotated={(made, scopes) => { setSecret({ secret: made, scopes, rotated: true }); show(null); }} />
      )}
    </div>
  );
}

function NewKey({ canGrantAdmin, onMade }: { canGrantAdmin: boolean; onMade: (secret: Secret) => void }) {
  const [form, setForm] = useState(NEW_KEY);
  const make = useAction();

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    const body = newKeyBody(form);
    if (typeof body === 'string') return make.setError(body);
    const made = await make.run(async () => {
      const key = await client.keys.create(body);
      onMade({ secret: key.key, scopes: key.scopes, publicId: key.public_id });
    });
    if (made) setForm(NEW_KEY);
  };

  return (
    <form className="mg-card" onSubmit={submit}>
      <div className="mg-card-head"><h3>New key</h3></div>
      <KeyFields tid="new-key" form={form} onChange={setForm} canGrantAdmin={canGrantAdmin} />
      <ErrorBanner error={make.error} testid="new-key-error" />
      <button type="submit" className="btn btn-primary" data-testid="create-key-btn" disabled={make.busy || !form.name.trim()}>Create Key</button>
    </form>
  );
}
