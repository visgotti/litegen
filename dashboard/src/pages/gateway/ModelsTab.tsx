import { useState, type FormEvent } from 'react';
import type { AdminModelView, ModelSchema } from '@litegen/sdk';
import ErrorBanner from '../../components/ErrorBanner';
import { useConfirm } from '../../components/confirm';
import { same } from '../../components/over-newest';
import { errorText } from '../../errors';
import { useAction } from '../../hooks/useAction';
import { useLoad } from '../../hooks/useLoad';
import { formatPrice } from '../../money';
import { client } from '../../sdk-client';

const laidOut = (schema: object) => JSON.stringify(schema, null, 2);

const TEMPLATE = laidOut({
  id: 'openai/my-model',
  provider: 'openai',
  media_type: 'image',
  display_name: 'My model',
  description: 'Added at runtime',
  pricing: { base_cost_usd: 0.04 },
  capabilities: { text_to_image: true },
  prompt: { required: true, max_length: 4000 },
});

/** The catalog's models switched off and on, and models added at runtime. */
export default function ModelsTab() {
  const models = useLoad('models', signal => client.admin.models.list(signal));
  const change = useAction();
  const save = useAction();
  const confirm = useConfirm();
  const [filter, setFilter] = useState('');
  const [draft, setDraft] = useState(TEMPLATE);
  // The runtime model whose schema is being changed, as it was read; null to add one.
  const [editing, setEditing] = useState<AdminModelView | null>(null);

  const all = models.data ?? [];
  const shown = all.filter(m => m.id.toLowerCase().includes(filter.trim().toLowerCase()));

  const edit = (m: AdminModelView | null) => {
    setEditing(m);
    setDraft(m ? laidOut(m.schema) : TEMPLATE);
    save.setError('');
  };
  // Two changes of one text can't be told apart, as those of a form's fields can.
  const mayReplace = async (read: AdminModelView, typed: ModelSchema) => {
    let now = read;
    if (!await save.run(async () => { now = await client.admin.models.get(read.id); })) return false;
    if (same(now.schema, read.schema) || same(now.schema, typed)) return true;
    // Theirs is what `Edit` opens from here on.
    models.reload();
    return confirm({
      title: `Replace ${read.id} as it was saved meanwhile?`,
      body: 'Somebody saved it since this page read it. Yours takes its place. To see theirs first, copy what you typed and open it again.',
      action: 'Replace model',
    });
  };
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    let schema: ModelSchema;
    try {
      schema = JSON.parse(draft) as ModelSchema;
    } catch (err) {
      return save.setError(`Model JSON does not parse: ${errorText(err)}`);
    }
    if (editing && !await mayReplace(editing, schema)) return;
    const saved = editing
      ? await save.run(() => client.admin.models.replace(editing.id, schema), { done: `Model ${editing.id} saved` })
      : await save.run(() => client.admin.models.create(schema), { done: `Model ${schema.id} added` });
    if (!saved) return;
    models.reload();
    if (editing) edit(null);
  };
  const act = async (fn: () => Promise<unknown>, done: string) => {
    if (await change.run(fn, { done })) models.reload();
  };
  const remove = async (m: AdminModelView) => {
    const yes = await confirm({
      title: `Delete the model ${m.id}?`,
      body: 'Its schema is deleted, and requests that name it are refused from then on. What it made stays.',
      action: 'Delete model',
    });
    if (yes) void act(() => client.admin.models.delete(m.id), `${m.id} deleted`);
  };

  return (
    <>
      <form className="mg-card" onSubmit={submit}>
        <div className="mg-card-head"><h3 id="model-form">{editing ? `Edit ${editing.id}` : 'Add a model'}</h3></div>
        <p className="mg-hint">
          A full model schema, the same shape as a <code>models/*.yaml</code> row and checked by the same rules. The vendor
          model called is the part of the id after <code>&lt;provider&gt;/</code>.
        </p>
        <textarea className="input mg-code" aria-labelledby="model-form" spellCheck={false} readOnly={save.busy} value={draft} data-testid="gateway-model-json" onChange={e => setDraft(e.target.value)} />
        <ErrorBanner error={save.error} testid="gateway-models-error" />
        <div className="mg-actions">
          <button type="submit" className="btn btn-primary" data-testid={editing ? 'gateway-model-save' : 'gateway-model-create'} disabled={save.busy}>{editing ? 'Save model' : 'Add model'}</button>
          {editing && <button type="button" className="btn btn-secondary" onClick={() => edit(null)}>Cancel</button>}
        </div>
      </form>

      <div className="mg-card">
        <div className="mg-card-head">
          <h3>
            Models{' '}
            {models.data && <span className="mg-muted" data-testid="gateway-model-counts">({all.length} total · {all.filter(m => m.source === 'runtime').length} runtime · {all.filter(m => m.disabled).length} disabled)</span>}
          </h3>
          <input className="input" type="search" placeholder="Filter" aria-label="Filter models" value={filter} data-testid="gateway-model-filter" onChange={e => setFilter(e.target.value)} />
        </div>
        <ErrorBanner error={models.error} testid="gateway-models-load-error" onRetry={models.reload} />
        <ErrorBanner error={change.error} testid="gateway-model-change-error" />
        {models.loading && <div className="mg-muted">Loading…</div>}
        {models.data && (
          <div className="table-container">
            <table>
              <thead><tr><th>Id</th><th>Source</th><th>Media</th><th>Base cost</th><th>Status</th><th>Actions</th></tr></thead>
              <tbody>
                {shown.map(m => (
                  <tr key={m.id} data-testid={`gateway-model-${m.id}`}>
                    <td className="mg-mono">{m.id}</td>
                    <td><span className="badge">{m.source}</span></td>
                    <td><span className={`badge ${m.schema.media_type}`}>{m.schema.media_type}</span></td>
                    <td className="nowrap">{formatPrice(m.schema.pricing.base_cost_usd)}</td>
                    <td><span className={`badge ${m.disabled ? 'unhealthy' : 'healthy'}`}>{m.disabled ? 'disabled' : 'enabled'}</span></td>
                    <td>
                      <div className="row-actions">
                        <button type="button" className="btn btn-secondary btn-small" data-testid={`gateway-model-toggle-${m.id}`} disabled={change.busy}
                          onClick={() => void act(() => client.admin.models.setDisabled(m.id, !m.disabled), `${m.id} ${m.disabled ? 'enabled' : 'disabled'}`)}>
                          {m.disabled ? 'Enable' : 'Disable'}
                        </button>
                        {m.source === 'runtime' && (
                          <>
                            <button type="button" className="btn btn-secondary btn-small" data-testid={`gateway-model-edit-${m.id}`} onClick={() => { edit(m); window.scrollTo({ top: 0 }); }}>Edit</button>
                            <button type="button" className="btn btn-danger btn-small" data-testid={`gateway-model-delete-${m.id}`} disabled={change.busy} onClick={() => void remove(m)}>Delete</button>
                          </>
                        )}
                      </div>
                    </td>
                  </tr>
                ))}
                {shown.length === 0 && <tr><td colSpan={6} className="empty-row">No model matches</td></tr>}
              </tbody>
            </table>
          </div>
        )}
      </div>
    </>
  );
}
