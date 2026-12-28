import { useState, type FormEvent } from 'react';
import { Link } from 'react-router-dom';
import type { EndUserView, PaginatedResponse } from '@litegen/sdk';
import Card from '../components/Card';
import ErrorBanner from '../components/ErrorBanner';
import Field from '../components/Field';
import FilterBar from '../components/FilterBar';
import LimitsEditor, { BudgetMeter } from '../components/LimitsEditor';
import Nothing from '../components/Nothing';
import PageHead from '../components/PageHead';
import Pager from '../components/Pager';
import Table from '../components/Table';
import When from '../components/When';
import { useConfirm } from '../components/confirm';
import { orNull } from '../components/limits';
import { useCan } from '../components/useCan';
import { useAction } from '../hooks/useAction';
import { useAlerts } from '../hooks/useAlerts';
import { useListFilters } from '../hooks/useListFilters';
import { useLoad } from '../hooks/useLoad';
import { useModels } from '../hooks/useModels';
import { numberIn } from '../numbers';
import { queryOf } from '../query';
import { clientHere } from '../sdk-client';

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
  const models = useModels(true);
  const alerts = useAlerts();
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
      <PageHead about={<>
        Your own customers: send <code>x-litegen-end-user: &lt;id&gt;</code> with a request, and it is counted for that one. An id not seen before is
        added by itself.{canEdit && ' Each can be blocked, and have a budget of its own.'}
      </>} />
      <ErrorBanner error={users.error} testid="end-users-error" onRetry={users.reload} />
      <ErrorBanner error={change.error} testid="end-user-error" />

      {canEdit && (
        <Card title="Add an end user">
          <form className="form-row" onSubmit={create}>
            <Field label="End user id"><input className="input" value={newId} placeholder="cust_123" data-testid="end-user-new-id" onChange={e => setNewId(e.target.value)} /></Field>
            <Field label="Alias"><input className="input" value={newAlias} placeholder="optional" data-testid="end-user-new-alias" onChange={e => setNewAlias(e.target.value)} /></Field>
            <Field label="Budget (USD)"><input className="input" value={newBudget} placeholder="none of its own" data-testid="end-user-new-budget" onChange={e => setNewBudget(e.target.value)} /></Field>
            <button type="submit" className="btn btn-primary" data-testid="end-user-create" disabled={change.busy || !newId.trim()}>Add end user</button>
          </form>
        </Card>
      )}

      <FilterBar testid="end-users" list={list} filters={[{ name: 'id', label: 'End user id', placeholder: 'the exact id' }]} />
      {users.loading && <div className="loading">Loading…</div>}
      {users.data && (
        <Table stacks rows={users.data.data} idOf={u => u.id} rowTestid={u => `end-user-row-${u.id}`} busy={users.pending} emptyTestid="end-users-empty"
          empty={found ? <>No end user has the id {found}. <button type="button" className="link-button" onClick={list.clear}>Show all of them</button></>
            : <Nothing of="end users" list={list}>One is here once a request names it{canEdit && ', or you add it above'}.</Nothing>}
          columns={[
            {
              head: 'End user',
              share: 18,
              cell: u => (
                <>
                  <code title={u.id}>{u.id}</code>
                  {renaming?.id === u.id ? (
                    <form className="row-actions" onSubmit={rename}>
                      <input className="input" aria-label={`Alias of ${u.id}`} data-testid="end-user-alias-input" autoFocus value={renaming.alias}
                        onChange={e => setRenaming({ id: u.id, alias: e.target.value })} />{' '}
                      <button type="submit" className="btn btn-primary btn-small" data-testid="end-user-alias-save" disabled={change.busy}>Save</button>{' '}
                      <button type="button" className="btn btn-small" onClick={() => setRenaming(null)}>Cancel</button>
                    </form>
                  ) : (
                    <span className="muted small beside">
                      <span title={u.alias ?? undefined}>{u.alias || 'no alias'}</span>
                      {canEdit && (
                        <button type="button" className="link-button" data-testid={`end-user-alias-edit-${u.id}`} aria-label={`Change the alias of ${u.id}`}
                          onClick={() => setRenaming({ id: u.id, alias: u.alias ?? '' })}>Edit</button>
                      )}
                    </span>
                  )}
                </>
              ),
            },
            { head: 'Status', cell: u => <span className={`badge ${u.blocked ? 'unhealthy' : 'healthy'}`} data-testid={`end-user-status-${u.id}`}>{u.blocked ? 'blocked' : 'active'}</span> },
            { head: 'Budget', cell: u => (u.limits ? <div className="budget-cell"><BudgetMeter limits={u.limits} /></div> : <span className="muted">none</span>) },
            { head: 'Last seen', className: 'nowrap', wideOnly: true, cell: u => (u.last_seen_at ? <When at={u.last_seen_at} as="ago" /> : <span className="muted">never</span>) },
            {
              head: 'Theirs',
              // All of the organization's, as this list is: a log has one application's.
              cell: u => <Link data-testid={`end-user-spend-${u.id}`} to={`/spend?${queryOf({ end_user: u.id })}`}>requests and spend</Link>,
            },
            canEdit && {
              head: 'Actions',
              acts: true,
              cell: u => (
                <span className="row-actions nowrap">
                  <button type="button" className="btn btn-small" disabled={change.busy} data-testid={`end-user-${u.blocked ? 'unblock' : 'block'}-${u.id}`}
                    onClick={() => void act(() => (u.blocked ? client.endUsers.unblock(u.id) : client.endUsers.block(u.id)), `${u.id} ${u.blocked ? 'unblocked' : 'blocked'}`)}>
                    {u.blocked ? 'Unblock' : 'Block'}
                  </button>
                  <button type="button" className="btn btn-small" aria-expanded={open === u.id} data-testid={`end-user-limits-${u.id}`}
                    onClick={() => setOpen(o => (o === u.id ? null : u.id))}>Limits</button>
                  <button type="button" className="btn btn-danger btn-small" disabled={change.busy} data-testid={`end-user-delete-${u.id}`} onClick={() => void remove(u)}>Delete</button>
                </span>
              ),
            },
          ]} />
      )}
      {users.data && <Pager testid="end-users" page={page} pages={users.data.total_pages} total={`${users.data.total.toLocaleString()} end users`} onPage={list.goTo} />}

      {open && (
        <div className="page-section">
          <LimitsEditor
            testid="end-user-limits" of={open} title={`Budget of the end user ${open}`} models={models} alerts={alerts} onChange={users.reload} ledTo
            afterwards="The gateway’s default for end users, if there is one, holds from then on."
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
