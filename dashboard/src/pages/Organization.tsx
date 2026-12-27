import { useState, type FormEvent } from 'react';
import type { Application } from '@litegen/sdk';
import AppAccessCard from '../components/AppAccessCard';
import AppStorageCard from '../components/AppStorageCard';
import ErrorBanner from '../components/ErrorBanner';
import NewOrganization from '../components/NewOrganization';
import { useConfirm } from '../components/confirm';
import { useCan } from '../components/useCan';
import { useTenant } from '../context/tenant';
import { useAction } from '../hooks/useAction';
import { client } from '../sdk-client';
import '../management.css';

// What a single-tenant gateway runs on, made with its database: the server
// keeps both, so neither is offered for deletion.
const DEPLOYMENT_ORG = '00000000-0000-0000-0000-000000000001';
const DEPLOYMENT_APP = '00000000-0000-0000-0000-000000000002';

/** The active organization: its name, its applications, and where the active one keeps its files. */
export default function Organization() {
  const { orgs, activeOrg, activeApp, apps, hosted, refresh } = useTenant();
  // What this role may change; the rest is shown read-only.
  const can = useCan();
  const org = orgs.find(o => o.id === activeOrg)!; // a person's page: they act in one
  const app = apps.find(a => a.id === activeApp);
  const readOnly = !(can('org:write') && can('app:write') && can('app:delete') && can('storage_cred:write'));

  return (
    <div>
      <h2 className="page-title">Organization</h2>
      {readOnly && <p data-testid="org-readonly-note" className="mg-hint">Only an owner or an admin can change these settings; your role reads them.</p>}

      <section className="card">
        <h3 className="card-title">Name</h3>
        {can('org:write') ? <RenameOrganization key={org.name} id={org.id} name={org.name} /> : <div data-testid="org-name">{org.name}</div>}
      </section>
      <Applications />
      {app ? (
        <>
          <AppStorageCard appId={app.id} name={app.name} />
          <AppAccessCard appId={app.id} name={app.name} />
        </>
      ) : <p className="mg-hint">An application has the settings of its storage here: create one first.</p>}

      {/* On a single-tenant gateway it is whoever runs it that makes them. */}
      {(hosted || can('system:config')) && (
        <section className="card">
          <h3 className="card-title">Another organization</h3>
          <p className="mg-hint">With its own people, applications, keys and budgets. You become its Owner.</p>
          <NewOrganization tid="org-new" />
        </section>
      )}
      {can('org:delete') && (hosted || org.id !== DEPLOYMENT_ORG) && <DeleteOrganization id={org.id} name={org.name} onDone={refresh} />}
    </div>
  );
}

function RenameOrganization({ id, name }: { id: string; name: string }) {
  const { refresh } = useTenant();
  const [typed, setTyped] = useState(name);
  const save = useAction();
  const submit = (e: FormEvent) => {
    e.preventDefault();
    void save.run(async () => {
      await client.orgs.update(id, { name: typed.trim() });
      await refresh();
    }, { done: 'Organization renamed' });
  };
  return (
    <>
      <form className="row-actions" onSubmit={submit}>
        <input className="input" aria-label="Organization name" data-testid="org-name-input" value={typed} onChange={e => setTyped(e.target.value)} />
        <button type="submit" className="btn btn-primary" data-testid="org-name-save" disabled={save.busy || !typed.trim() || typed.trim() === name}>Save</button>
      </form>
      <ErrorBanner error={save.error} testid="org-name-error" />
    </>
  );
}

function Applications() {
  const { activeOrg, apps, hosted, refresh } = useTenant();
  const can = useCan();
  const change = useAction();
  const confirm = useConfirm();
  const [name, setName] = useState('');
  const [renaming, setRenaming] = useState<{ id: string; name: string } | null>(null);

  const act = (fn: () => Promise<unknown>, done: string) => change.run(async () => { await fn(); await refresh(); }, { done });

  const create = async (e: FormEvent) => {
    e.preventDefault();
    if (await act(() => client.orgs.apps.create(activeOrg!, { name: name.trim() }), 'Application created')) setName('');
  };
  const rename = async (e: FormEvent) => {
    e.preventDefault();
    if (renaming && await act(() => client.apps.update(renaming.id, { name: renaming.name.trim() }), 'Application renamed')) setRenaming(null);
  };
  const remove = async (a: Application) => {
    const yes = await confirm({
      title: `Delete the application “${a.name}”?`,
      body: 'Its API keys stop working at once. Its generations, their files in litegen’s store, its logs, uploads and settings are deleted with it. Files in a bucket of its own stay there.',
      action: 'Delete application',
    });
    if (yes) void act(() => client.apps.delete(a.id), 'Application deleted');
  };

  return (
    <section className="card">
      <h3 className="card-title">Applications</h3>
      <div className="form-stack">
        {apps.length === 0 && <div className="mg-muted">No applications yet.</div>}
        {apps.map(a => (
          <div key={a.id} className="list-row" data-testid={`app-row-${a.id}`}>
            {renaming?.id === a.id ? (
              <form className="row-actions" onSubmit={rename}>
                <input className="input" aria-label={`Name of ${a.name}`} data-testid="app-rename-name" autoFocus value={renaming.name} onChange={e => setRenaming({ id: a.id, name: e.target.value })} />
                <button type="submit" className="btn btn-primary btn-small" data-testid="app-rename-save" disabled={change.busy || !renaming.name.trim()}>Save</button>
                <button type="button" className="btn btn-secondary btn-small" onClick={() => setRenaming(null)}>Cancel</button>
              </form>
            ) : (
              <>
                <span>{a.name}</span>
                <span className="row-actions">
                  {can('app:write') && <button type="button" className="btn btn-secondary btn-small" data-testid={`app-rename-${a.id}`} onClick={() => setRenaming({ id: a.id, name: a.name })}>Rename</button>}
                  {can('app:delete') && (hosted || a.id !== DEPLOYMENT_APP) && <button type="button" className="btn btn-danger btn-small" data-testid={`app-delete-${a.id}`} disabled={change.busy} onClick={() => void remove(a)}>Delete</button>}
                </span>
              </>
            )}
          </div>
        ))}
        {can('app:write') && (
          <form className="row-actions" onSubmit={create}>
            <input className="input" aria-label="New application name" data-testid="app-create-name" placeholder="New application name" value={name} onChange={e => setName(e.target.value)} />
            <button type="submit" className="btn btn-primary" data-testid="app-create-submit" disabled={change.busy || !name.trim()}>Create app</button>
          </form>
        )}
        <ErrorBanner error={change.error} testid="apps-error" />
      </div>
    </section>
  );
}

function DeleteOrganization({ id, name, onDone }: { id: string; name: string; onDone: () => Promise<void> }) {
  const confirm = useConfirm();
  const remove = useAction();
  const press = async () => {
    const yes = await confirm({
      title: `Delete the organization “${name}”?`,
      body: 'Everything in it is deleted: its applications and API keys, generations and their files in litegen’s store, logs, budgets, vendor keys and invitations. Its people lose access at once. Nothing of it can be brought back.',
      action: 'Delete organization',
      typed: name,
    });
    if (yes) void remove.run(async () => { await client.orgs.delete(id); await onDone(); }, { done: `${name} deleted` });
  };
  return (
    <section className="card">
      <h3 className="card-title">Delete this organization</h3>
      <p className="mg-hint">With everything in it, for everyone, for good.</p>
      <ErrorBanner error={remove.error} testid="org-delete-error" />
      <button type="button" className="btn btn-danger" data-testid="org-delete" disabled={remove.busy} onClick={() => void press()}>Delete organization</button>
    </section>
  );
}
