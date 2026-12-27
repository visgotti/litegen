import { useState, type FormEvent, type ReactNode } from 'react';
import { Link } from 'react-router-dom';
import { useAction } from '../hooks/useAction';
import { formOfKey, keyChanges } from '../pages/key-form';
import { KEY_TONE } from '../pages/key-list';
import { quotaText } from '../pages/key-quota';
import { scopeLabel } from '../pages/key-scopes';
import type { ListedKey } from '../reads';
import { client } from '../sdk-client';
import CopyButton from './CopyButton';
import ErrorBanner from './ErrorBanner';
import KeyDeliveries from './KeyDeliveries';
import KeyFields from './KeyFields';
import SidePanel from './SidePanel';
import Total from './Total';
import When from './When';
import { useConfirm } from './confirm';
import { useCan } from './useCan';

const at = (iso: string) => new Date(iso).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' });

/** One API key: whose it is, what it may do and has done, and everything one can do with it. */
export default function KeyPanel({ of: k, onChange, onRotated, onClose }: {
  /** Undefined for an address that names a key which isn't here. */
  of?: ListedKey;
  /** It is another now: read it again. */
  onChange: () => void;
  /** Its new secret, which the server shows this once. */
  onRotated: (secret: string, scopes: string) => void;
  onClose: () => void;
}) {
  return (
    <SidePanel title={k?.name ?? 'API key'} testid="key-panel" closeTestid="key-panel-close" onClose={onClose}>
      <div className="side-panel-content">
        {k ? <Key k={k} onChange={onChange} onRotated={onRotated} /> : (
          <p>There is no such key here. It may be another application&apos;s, or somebody else&apos;s that you may not read.</p>
        )}
      </div>
    </SidePanel>
  );
}

function Key({ k, onChange, onRotated }: { k: ListedKey; onChange: () => void; onRotated: (secret: string, scopes: string) => void }) {
  const can = useCan();
  const mayEither = (what: string) => can(`${what}:any`) || can(`${what}:own`);
  const canWrite = mayEither('key:write');
  const change = useAction();
  const confirm = useConfirm();
  const [editing, setEditing] = useState(false);
  const [deliveries, setDeliveries] = useState(false);
  // What its webhook answered when it was tried.
  const [tried, setTried] = useState<{ text: string; ok: boolean } | null>(null);
  const { status } = k;

  const act = async (fn: () => Promise<unknown>, done?: string) => {
    if (await change.run(fn, { done })) onChange();
  };
  const rotate = async () => {
    const yes = await confirm({
      title: `Rotate “${k.name}”?`,
      body: 'It gets a new secret, shown to you once. Whatever uses the old one is refused from that moment on.',
      action: 'Rotate key',
    });
    if (yes) void act(async () => onRotated((await client.keys.rotate(k.id)).key, k.scopes));
  };
  const revoke = async () => {
    const yes = await confirm({
      title: `Revoke “${k.name}”?`,
      body: 'Every request made with it is refused from now on, and it can’t be brought back. To stop it only for a while, block it instead.',
      action: 'Revoke key',
    });
    if (yes) void act(() => client.keys.delete(k.id), `${k.name} revoked`);
  };
  const tryHook = () => change.run(async () => {
    const r = await client.keys.testWebhook(k.id);
    const text = r.error ? `Not reached: ${r.error}` : r.status_code == null ? (r.delivered ? 'Delivered' : 'Not delivered') : `Answered ${r.status_code}`;
    setTried({ text, ok: r.delivered });
  });

  const fact = (name: string, value: ReactNode) => <><dt>{name}</dt><dd>{value}</dd></>;
  const button = (label: string, testid: string, onClick: () => void, danger = false) => (
    <button type="button" className={`btn ${danger ? 'btn-danger' : 'btn-secondary'} btn-small`} data-testid={`${testid}-${k.id}`} disabled={change.busy} onClick={onClick}>{label}</button>
  );
  const link = (label: string, name: string, to: string) => <Link className="btn btn-secondary btn-small" data-testid={`key-${name}-link`} to={to}>{label}</Link>;

  return (
    <>
      <ErrorBanner error={change.error} testid="key-error" />
      <dl className="facts">
        {fact('Status', <span className={`badge ${KEY_TONE[status]}`} data-testid="key-panel-status">{status}</span>)}
        {fact('Key id', <span className="row-actions"><code className="select-all">{k.public_id ?? `${k.prefix}…`}</code><CopyButton small text={k.public_id ?? k.prefix} what="the key's id" /></span>)}
        {fact('Access', <>{scopeLabel(k.scopes) !== k.scopes && `${scopeLabel(k.scopes)} `}<code className="mg-muted">{k.scopes || '—'}</code></>)}
        {k.owner !== undefined && fact('Belongs to', k.owner ? k.owner.email ?? 'a former member' : 'the organization')}
        {fact('Made', at(k.created_at))}
        {k.last_used_at !== undefined && fact('Last used', k.last_used_at ? <When at={k.last_used_at} ago /> : 'never')}
        {fact('Expires', <span data-testid={`key-expires-${k.id}`}>{k.expires_at ? at(k.expires_at) : 'never'}</span>)}
        {fact('Spent', k.token_quota == null ? <><Total usd={k.tokens_used} /><span className="mg-muted">, no quota</span></> : quotaText(k))}
        {fact('Requests / minute', <span data-testid={`key-rpm-${k.id}`}>{k.rpm_limit?.toLocaleString() ?? '—'}</span>)}
        {k.webhook_url && fact('Webhook', k.webhook_url)}
      </dl>
      <div className="mg-actions">
        {can('org:read') && link('Its requests', 'requests', `/logs?key_id=${k.id}`)}
        {can('org:read') && link('Its spend', 'spend', `/spend?key_id=${k.id}`)}
        {can('org:read') && link('Its budget', 'budget', `/budgets?key=${k.id}`)}
        {can('audit:read') && link('Who changed it', 'audit', `/audit?target_id=${k.id}`)}
      </div>
      <div className="mg-actions">
        {canWrite && status !== 'revoked' && button('Edit', 'edit-key', () => setEditing(now => !now))}
        {canWrite && status === 'active' && button('Rotate', 'key-rotate', () => void rotate())}
        {canWrite && status === 'active' && button('Block', 'key-block', () => void act(() => client.keys.block(k.id), `${k.name} blocked`))}
        {canWrite && status === 'blocked' && button('Unblock', 'key-unblock', () => void act(() => client.keys.unblock(k.id), `${k.name} unblocked`))}
        {k.webhook_url && button('Deliveries', 'key-deliveries', () => setDeliveries(now => !now))}
        {mayEither('key:test_webhook') && k.webhook_url && status !== 'revoked' && button('Test hook', 'key-test-webhook', () => void tryHook())}
        {mayEither('key:delete') && status !== 'revoked' && button('Revoke', 'revoke-key', () => void revoke(), true)}
        {tried && <span className={tried.ok ? 'said-yes' : 'said-no'} data-testid={`key-test-webhook-result-${k.id}`}>{tried.text}</span>}
      </div>
      {editing && <div className="mg-actions" data-testid={`edit-row-${k.id}`}><EditKey of={k} onDone={saved => { setEditing(false); if (saved) onChange(); }} /></div>}
      {deliveries && <div className="mg-actions"><KeyDeliveries keyId={k.id} canRedeliver={mayEither('key:test_webhook')} /></div>}
    </>
  );
}

function EditKey({ of: key, onDone }: { of: ListedKey; onDone: (saved: boolean) => void }) {
  const canGrantAdmin = useCan()('key:write:any');
  const [shown] = useState(() => formOfKey(key));
  const [form, setForm] = useState(shown);
  const save = useAction();

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    const changes = keyChanges(shown, form);
    if (typeof changes === 'string') return save.setError(changes);
    if (!changes) return onDone(false);
    if (await save.run(() => client.keys.patch(key.id, changes), { done: `${form.name.trim()} saved` })) onDone(true);
  };

  return (
    <form className="nested" onSubmit={submit}>
      <KeyFields tid="edit" form={form} onChange={setForm} canGrantAdmin={canGrantAdmin} />
      <ErrorBanner error={save.error} testid="edit-key-error" />
      <div className="mg-actions">
        <button type="submit" className="btn btn-primary" data-testid="save-edit-btn" disabled={save.busy}>Save</button>
        <button type="button" className="btn btn-secondary" onClick={() => onDone(false)}>Cancel</button>
      </div>
    </form>
  );
}
