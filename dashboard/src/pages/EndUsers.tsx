import { useState, type FormEvent } from 'react';
import { Link } from 'react-router-dom';
import type { EndUserView, PaginatedResponse } from '@litegen/sdk';
import ErrorBanner from '../components/ErrorBanner';
import LimitsEditor, { BudgetMeter } from '../components/LimitsEditor';
import Pager from '../components/Pager';
import Table from '../components/Table';
import When from '../components/When';
import { useConfirm } from '../components/confirm';
import { orNull } from '../components/limits';
import { useCan } from '../components/useCan';
import { useAction } from '../hooks/useAction';
import { useListFilters } from '../hooks/useListFilters';
import { useLoad } from '../hooks/useLoad';
import { numberIn } from '../numbers';
import { queryOf } from '../query';
import { clientHere } from '../sdk-client';
import '../management.css';

/** End users: your callers' customers, tracked per request with `x-litegen-end-user`. */
export default function EndUsers() {
  // An end user's address names no organization, and the same id may be somebody else's in another.
  const [client] = useState(clientHere);
  // Everyone reads them; changing them takes org:write, as the server checks it.
  const canEdit = useCan()('org:write');
  // One by its id, which a request leads to, or a page of them all.
  const list = useListFilters(['id']);
  const { applied: { id: found }, page } = list;
  const users = useLoad(found ? `id:${found}` : `page:${page}`, async (signal): Promise<Pick<PaginatedResponse<EndUserView>, 'data' | 'total' | 'total_pages'>> => {
    if (!found) return client.endUsers.listPage({ page, perPage: 50 }, signal);
    const one = await orNull(client.endUsers.get(found, undefined, signal));
    return { data: one ? [one] : [], total: one ? 1 : 0, total_pages: 1 };
  });
  const models = useLoad('models', signal => client.models.list({ all: true }, signal));
  const change = useAction();
  const confirm = useConfirm();
  const [newId, setNewId] = useState('');
  const [newAlias, setNewAlias] = useState('');
  const [newBudget, setNewBudget] = useState('');
  const [open, setOpen] = useState<string | null>(null);
  const [renaming, setRenaming] = useState<{ id: string; alias: string } | null>(null);

  const act = async (fn: () => Promise<unknown>, done: string) => {
    const ok = await change.run(fn, { done });
    if (ok) users.reload();
    return ok;
  };

  const create = async (e: FormEvent) => {
    e.preventDefault();
    const id = newId.trim();
    if (!id) return;
    const budget = numberIn(newBudget, 'Budget', { min: 0 });
    if (typeof budget === 'string') {
      change.setError(budget);
      return;
    }
    const made = await act(() => client.endUsers.create({
      id, alias: newAlias.trim() || null, limits: budget === null ? null : { max_budget_usd: budget },
    }), `End user ${id} created`);
    if (!made) return;
    setNewId('');
    setNewAlias('');
    setNewBudget('');
  };

  const rename = async (e: FormEvent) => {
    e.preventDefault();
    if (!renaming) return;
    const { id, alias } = renaming;
    if (await act(() => client.endUsers.update(id, { alias: alias.trim() }), `${id} renamed`)) setRenaming(null);
  };

  const remove = async (u: EndUserView) => {
    const yes = await confirm({
      title: `Delete end user ${u.id}?`,
      body: 'Its budget, limits and block are deleted. The charges stay in the spend log, and a request that names it again registers it afresh, with only the gateway\'s default budget, if there is one.',
      action: 'Delete',
    });
    if (yes && await act(() => client.endUsers.delete(u.id), `${u.id} deleted`)) setOpen(o => (o === u.id ? null : o));
  };

  return (
    <div>
      <h2 className="page-title">End users</h2>
      <p className="mg-hint">
        Send <code>x-litegen-end-user: &lt;id&gt;</code> with a generation to attribute it to one of your customers.
        Unknown ids are registered on first sight.{canEdit && ' Block an end user or give it a budget of its own.'}
      </p>
      <ErrorBanner error={users.error} testid="end-users-error" onRetry={users.reload} />
      <ErrorBanner error={change.error} testid="end-user-error" />

      {canEdit && (
        <form className="mg-row mg-card" onSubmit={create}>
          <label>End user id<input className="input" value={newId} placeholder="cust_123" data-testid="end-user-new-id" onChange={e => setNewId(e.target.value)} /></label>
          <label>Alias<input className="input" value={newAlias} placeholder="optional" data-testid="end-user-new-alias" onChange={e => setNewAlias(e.target.value)} /></label>
          <label>Budget (USD)<input className="input" value={newBudget} placeholder="none of its own" data-testid="end-user-new-budget" onChange={e => setNewBudget(e.target.value)} /></label>
          <button type="submit" className="btn btn-primary" data-testid="end-user-create" disabled={change.busy || !newId.trim()}>Add end user</button>
        </form>
      )}

      {users.loading && <div className="loading">Loading end users…</div>}
      <form className="mg-row" role="search" onSubmit={e => { e.preventDefault(); list.apply(); }}>
        <input className="input find" type="search" placeholder="Find by id" aria-label="Find an end user by id" data-testid="end-user-find" value={list.draft.id}
          onChange={e => { list.set({ id: e.target.value }); if (!e.target.value && found) list.clear(); }} />
        <button type="submit" className="btn btn-secondary" data-testid="end-user-find-go">Find</button>
      </form>
      {users.data?.data.length === 0 && (
        <div className="mg-muted" data-testid="end-users-empty">{found ? `No end user has the id ${found}.` : page > 1 ? 'No end users on this page.' : 'No end users yet.'}</div>
      )}
      {users.data && users.data.data.length > 0 && (
        <Table rows={users.data.data} idOf={u => u.id} rowTestid={u => `end-user-row-${u.id}`} busy={users.pending} empty=""
          columns={[
            {
              head: 'End user',
              share: 100,
              cell: u => (
                <>
                  <span className="mg-mono" title={u.id}>{u.id}</span>
                  {renaming?.id === u.id ? (
                    <form className="row-actions" onSubmit={rename}>
                      <input className="input" aria-label={`Alias of ${u.id}`} data-testid="end-user-alias-input" autoFocus value={renaming.alias}
                        onChange={e => setRenaming({ id: u.id, alias: e.target.value })} />{' '}
                      <button type="submit" className="btn btn-primary btn-small" data-testid="end-user-alias-save" disabled={change.busy}>Save</button>{' '}
                      <button type="button" className="btn btn-secondary btn-small" onClick={() => setRenaming(null)}>Cancel</button>
                    </form>
                  ) : (
                    <span className="mg-muted mg-small">
                      {u.alias || 'no alias'}
                      {canEdit && (
                        <>
                          {' '}
                          <button type="button" className="link-button" data-testid={`end-user-alias-edit-${u.id}`} aria-label={`Change the alias of ${u.id}`}
                            onClick={() => setRenaming({ id: u.id, alias: u.alias ?? '' })}>
                            Edit
                          </button>
                        </>
                      )}
                    </span>
                  )}
                </>
              ),
            },
            { head: 'Status', cell: u => <span className={`badge ${u.blocked ? 'unhealthy' : 'healthy'}`} data-testid={`end-user-status-${u.id}`}>{u.blocked ? 'blocked' : 'active'}</span> },
            { head: 'Budget', cell: u => (u.limits ? <div style={{ minWidth: 160 }}><BudgetMeter limits={u.limits} /></div> : <span className="mg-muted">none</span>) },
            { head: 'Last seen', className: 'nowrap', wideOnly: true, cell: u => (u.last_seen_at ? <When at={u.last_seen_at} ago /> : 'never') },
            {
              head: 'Theirs',
              className: 'nowrap',
              cell: u => (
                <>
                  <Link className="text-link" data-testid={`end-user-requests-${u.id}`} to={`/logs?${queryOf({ end_user: u.id })}`}>requests</Link>{' · '}
                  <Link className="text-link" data-testid={`end-user-spend-${u.id}`} to={`/spend?${queryOf({ end_user: u.id })}`}>spend</Link>
                </>
              ),
            },
            canEdit && {
              head: 'Actions',
              className: 'nowrap',
              cell: u => (
                <span className="row-actions" style={{ flexWrap: 'nowrap' }}>
                  <button type="button" className="btn btn-secondary btn-small" disabled={change.busy} data-testid={`end-user-${u.blocked ? 'unblock' : 'block'}-${u.id}`}
                    onClick={() => void act(() => (u.blocked ? client.endUsers.unblock(u.id) : client.endUsers.block(u.id)), `${u.id} ${u.blocked ? 'unblocked' : 'blocked'}`)}>
                    {u.blocked ? 'Unblock' : 'Block'}
                  </button>
                  <button type="button" className="btn btn-secondary btn-small" aria-expanded={open === u.id} data-testid={`end-user-limits-${u.id}`}
                    onClick={() => setOpen(o => (o === u.id ? null : u.id))}>Limits</button>
                  <button type="button" className="btn btn-danger btn-small" disabled={change.busy} data-testid={`end-user-delete-${u.id}`} onClick={() => void remove(u)}>Delete</button>
                </span>
              ),
            },
          ]} />
      )}
      {users.data && <Pager testid="end-users" page={page} pages={users.data.total_pages} total={`${users.data.total.toLocaleString()} end users`} onPage={list.goTo} />}

      {open && (
        <div style={{ marginTop: 16 }}>
          <LimitsEditor
            testid="end-user-limits" of={open} title={`End-user budget — ${open}`} models={models} onChange={users.reload} ledTo
            afterwards="The gateway's default for end users, if there is one, holds from then on."
            load={signal => orNull(client.endUsers.limits.get(open, undefined, signal))}
            save={b => client.endUsers.limits.set(open, b)}
            remove={() => client.endUsers.limits.delete(open)}
            resetSpend={() => client.endUsers.limits.resetSpend(open)}
          />
        </div>
      )}
    </div>
  );
}
