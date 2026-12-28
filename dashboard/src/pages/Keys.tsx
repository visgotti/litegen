import { useState, type FormEvent } from 'react';
import { useSearchParams } from 'react-router-dom';
import Card from '../components/Card';
import CopyButton from '../components/CopyButton';
import ErrorBanner from '../components/ErrorBanner';
import KeyFields from '../components/KeyFields';
import KeyPanel from '../components/KeyPanel';
import KeySpent from '../components/KeySpent';
import ListHead from '../components/ListHead';
import Nothing from '../components/Nothing';
import OwnOnly from '../components/OwnOnly';
import SecretBanner from '../components/SecretBanner';
import Table, { Apart } from '../components/Table';
import When from '../components/When';
import { useCan } from '../components/useCan';
import { useAction } from '../hooks/useAction';
import { useLoad } from '../hooks/useLoad';
import { client } from '../sdk-client';
import { NEW_KEY, newKeyBody } from './key-form';
import { KEY_TONE, keysFound } from './key-list';
import { budgetOf } from './key-quota';
import { scopeLabel } from './key-scopes';

/** How many rows show before one asks for all. */
const FIRST = 50;

interface Secret { secret: string; scopes: string; publicId?: string; rotated?: boolean }

const time = (iso: string | null | undefined) => (iso ? new Date(iso).getTime() : 0);

/** The application's API keys: making them, finding one, and each with what one can do with it in a panel of its own. */
export default function Keys() {
  const can = useCan();
  const everybodys = can('key:read:any');
  const mayMake = can('key:write:any') || can('key:write:own');
  const keys = useLoad('keys', signal => client.keys.list(signal));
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
      <ListHead testid="keys" onRefresh={keys.reload} />
      {secret && <SecretBanner {...secret} />}
      {mayMake && <NewKey canGrantAdmin={can('key:write:any')} onMade={made => { setSecret(made); keys.reload(); }} />}

      <OwnOnly all={everybodys} what="API keys" />
      <ErrorBanner error={keys.error} testid="keys-error" onRetry={keys.reload} />
      {keys.loading && <div className="loading">Loading…</div>}
      {keys.data && (
        <>
          {keys.data.length > 0 && <div className="form-row">
            <input className="input find" type="search" placeholder={everybodys ? 'Find by name, id or owner' : 'Find by name or id'} aria-label="Find a key" data-testid="keys-find" value={typed} onChange={e => setTyped(e.target.value)} />
            {gone > 0 && (
              <label className="toggle-row">
                <input type="checkbox" data-testid="keys-revoked" checked={revoked} onChange={e => setRevoked(e.target.checked)} />
                Show revoked keys ({gone})
              </label>
            )}
          </div>}
          <Table testid="keys-table" rows={shown} most={all ? undefined : FIRST} idOf={k => k.id} rowTestid={k => `key-row-${k.id}`} emptyTestid="no-keys-msg"
            empty={keys.data.length === 0 ? <Nothing of="API keys">{mayMake && 'Each app that calls LiteGen has one of its own: create the first above.'}</Nothing>
              : <>No key in use matches.{hidden > 0 && <> {hidden} revoked {hidden === 1 ? 'one does' : 'ones do'}. <button type="button" className="link-button" onClick={() => setRevoked(true)}>Show {hidden === 1 ? 'it' : 'them'}</button></>}</>}
            opens={{ onPress: k => show(k.id), label: k => `Open the key ${k.name}`, testid: k => `key-open-${k.id}` }}
            columns={[
              {
                head: 'Name',
                share: 60,
                sortBy: k => k.name,
                cell: k => (
                  <>
                    <span data-testid={`key-name-${k.id}`} title={k.name}>{k.name}</span>
                    <span className="muted small" data-testid={`key-scopes-${k.id}`}>{scopeLabel(k.scopes) !== k.scopes && `${scopeLabel(k.scopes)} · `}<code>{k.scopes || '—'}</code></span>
                  </>
                ),
              },
              {
                head: 'Key id',
                wideOnly: true,
                cell: k => (
                  <Apart className="beside">
                    <code data-testid={`key-public-id-${k.id}`} title={k.public_id ?? undefined}>{k.public_id ?? `${k.prefix}…`}</code>
                    <CopyButton small text={k.public_id ?? k.prefix} what="the key’s id" testid={`key-copy-${k.id}`} />
                  </Apart>
                ),
              },
              everybodys && keys.data.some(k => k.owner) && { head: 'Belongs to', share: 40, phone: false, sortBy: k => k.owner?.email ?? '', cell: k => <span title={k.owner?.email ?? undefined}>{k.owner?.email ?? <span className="muted">{k.owner ? 'a former member' : 'the organization'}</span>}</span> },
              { head: 'Created', className: 'nowrap', wideOnly: true, sortBy: k => time(k.created_at), cell: k => <When at={k.created_at} as="day" /> },
              { head: 'Last used', className: 'nowrap', phone: false, sortBy: k => time(k.last_used_at), cell: k => (k.last_used_at ? <When at={k.last_used_at} as="ago" /> : <span className="muted">never</span>) },
              { head: 'Spent', sortBy: k => budgetOf(k)?.spend_usd ?? k.tokens_used, cell: k => <div data-testid={`key-quota-${k.id}`}><KeySpent of={k} /></div> },
              {
                head: 'Status',
                className: 'nowrap',
                cell: k => (
                  <>
                    <span className={`badge ${KEY_TONE[k.status]}`} data-testid={`key-status-${k.id}`}>{k.status}</span>
                    {k.status === 'active' && k.expires_at && <div className="muted small">until <When at={k.expires_at} as="day" /></div>}
                  </>
                ),
              },
            ]} />
          {!all && shown.length > FIRST && (
            <p className="form-actions"><button type="button" className="btn" data-testid="keys-show-all" onClick={() => setAll(true)}>Show all {shown.length.toLocaleString()} keys</button></p>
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
    <Card title="New key">
      <form onSubmit={submit}>
        <KeyFields tid="new-key" form={form} onChange={setForm} canGrantAdmin={canGrantAdmin} save={make} />
        <button type="submit" className="btn btn-primary" data-testid="create-key-btn" disabled={make.busy || !form.name.trim()}>Create key</button>
      </form>
    </Card>
  );
}
