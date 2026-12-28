import { useState, type FormEvent } from 'react';
import type { AdminModelView, ModelSchema } from '@litegen/sdk';
import Card from '../../components/Card';
import ErrorBanner from '../../components/ErrorBanner';
import MediaBadge from '../../components/MediaBadge';
import Table from '../../components/Table';
import { useConfirm } from '../../components/confirm';
import { same } from '../../components/over-newest';
import { errorText } from '../../errors';
import { useAction } from '../../hooks/useAction';
import { useLoad } from '../../hooks/useLoad';
import { charged, formatCost, formatPrice } from '../../money';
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
  // The rows have the providers' prices, and what the gateway adds to them is one of its settings.
  const models = useLoad('models', async signal => {
    const [rows, settings] = await Promise.all([client.admin.models.list(signal), client.admin.settings.get(signal)]);
    return { rows, markup: settings.effective_cost_markup_percent };
  });
  const change = useAction();
  const save = useAction();
  const confirm = useConfirm();
  const [filter, setFilter] = useState('');
  const [draft, setDraft] = useState(TEMPLATE);
  // The runtime model whose schema is being changed, as it was read; null to add one.
  const [editing, setEditing] = useState<AdminModelView | null>(null);

  const all = models.data?.rows ?? [];
  const markup = models.data?.markup ?? 0;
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

  const count = (which: (m: AdminModelView) => boolean) => all.filter(which).length.toLocaleString();

  return (
    <>
      <Card title={editing ? `Edit ${editing.id}` : 'Add a model'} titleId="model-form" about={<>
        A full model schema, the same shape as a <code>models/*.yaml</code> row and checked by the same rules. What the provider calls the model is
        the part of the id after <code>&lt;provider&gt;/</code>.
      </>}>
        <form onSubmit={submit}>
          <textarea className="input code" aria-labelledby="model-form" spellCheck={false} readOnly={save.busy} value={draft} data-testid="gateway-model-json" onChange={e => setDraft(e.target.value)} />
          <ErrorBanner error={save.error} testid="gateway-models-error" />
          <div className="form-actions">
            <button type="submit" className="btn btn-primary" data-testid={editing ? 'gateway-model-save' : 'gateway-model-create'} disabled={save.busy}>{editing ? 'Save model' : 'Add model'}</button>
            {editing && <button type="button" className="btn" onClick={() => edit(null)}>Cancel</button>}
          </div>
        </form>
      </Card>

      <Card title={<>Models {models.data && <small data-testid="gateway-model-counts">{all.length.toLocaleString()} in all · {count(m => m.source === 'runtime')} added here · {count(m => m.disabled)} disabled</small>}</>}
        beside={<input className="input find" type="search" placeholder="Find a model" aria-label="Find a model" value={filter} data-testid="gateway-model-filter" onChange={e => setFilter(e.target.value)} />}>
        <ErrorBanner error={models.error} testid="gateway-models-load-error" onRetry={models.reload} />
        <ErrorBanner error={change.error} testid="gateway-model-change-error" />
        {models.loading && <div className="muted">Loading…</div>}
        {models.data && (
          <Table stacks rows={shown} idOf={m => m.id} rowTestid={m => `gateway-model-${m.id}`} empty="No model matches."
            columns={[
              { head: 'Model', cell: m => <code>{m.id}</code> },
              { head: 'Source', wideOnly: true, cell: m => <span className="badge">{m.source}</span> },
              { head: 'Type', cell: m => <MediaBadge type={m.schema.media_type} /> },
              {
                head: 'Price',
                className: 'nowrap',
                cell: ({ schema: { pricing: { base_cost_usd: usd } } }) => (
                  <>{formatPrice(charged(usd, markup))}{markup > 0 && usd > 0 && <div className="muted small">its provider’s: {formatCost(usd)}</div>}</>
                ),
              },
              { head: 'Status', cell: m => <span className={`badge ${m.disabled ? 'unhealthy' : 'healthy'}`}>{m.disabled ? 'disabled' : 'enabled'}</span> },
              {
                head: 'Actions',
                acts: true,
                cell: m => (
                  <div className="row-actions">
                    <button type="button" className="btn btn-small" data-testid={`gateway-model-toggle-${m.id}`} disabled={change.busy}
                      onClick={() => void act(() => client.admin.models.setDisabled(m.id, !m.disabled), `${m.id} ${m.disabled ? 'enabled' : 'disabled'}`)}>
                      {m.disabled ? 'Enable' : 'Disable'}
                    </button>
                    {m.source === 'runtime' && (
                      <>
                        <button type="button" className="btn btn-small" data-testid={`gateway-model-edit-${m.id}`} onClick={() => { edit(m); window.scrollTo({ top: 0 }); }}>Edit</button>
                        <button type="button" className="btn btn-danger btn-small" data-testid={`gateway-model-delete-${m.id}`} disabled={change.busy} onClick={() => void remove(m)}>Delete</button>
                      </>
                    )}
                  </div>
                ),
              },
            ]} />
        )}
      </Card>
    </>
  );
}
