import { useState, type FormEvent } from 'react';
import { client } from '../sdk-client';
import { useTenant } from '../context/tenant';
import { useAction } from '../hooks/useAction';
import ErrorBanner from './ErrorBanner';

/** Make an organization, and go on acting in it. Whether they may is the server's to say. Test ids: `${tid}-name`, `-create`, `-note`, `-error`. */
export default function NewOrganization({ tid }: { tid: string }) {
  const { hosted, refresh, switchOrg } = useTenant();
  const [name, setName] = useState('');
  const make = useAction();

  const submit = (e: FormEvent) => {
    e.preventDefault();
    void make.run(async () => {
      const made = await client.orgs.create({ name: name.trim() });
      await refresh();
      await switchOrg(made.id);
    });
  };

  return (
    <>
      {hosted && (
        <p className="mg-hint" data-testid={`${tid}-note`}>
          If this gateway gives new accounts a budget on its vendor keys, only the organization they signed up with has it: another one
          then uses vendor keys of its own.
        </p>
      )}
      <form className="mg-row" onSubmit={submit}>
        <label>
          Organization name
          <input className="input" data-testid={`${tid}-name`} placeholder="Acme Inc." value={name} onChange={e => setName(e.target.value)} />
        </label>
        <button className="btn btn-primary" data-testid={`${tid}-create`} type="submit" disabled={make.busy || !name.trim()}>Create organization</button>
      </form>
      <ErrorBanner error={make.error} testid={`${tid}-error`} />
    </>
  );
}
