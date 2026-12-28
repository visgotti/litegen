import type { components } from '@litegen/sdk';
import PeoplePage from '../components/PeoplePage';
import When from '../components/When';
import { outranks } from '../components/permissions';
import { useCan } from '../components/useCan';
import { useTenant } from '../context/tenant';
import { client } from '../sdk-client';

type User = components['schemas']['PublicUser'];

/** The accounts of a single-tenant gateway, and what whoever is signed in may do to each. */
export default function Users() {
  const { who, user, refresh } = useTenant();
  const can = useCan();
  const below = outranks(who);
  // A person never acts on their own account here; an admin key is nobody's.
  const mayAct = (u: User) => can('user:write:any') && u.id !== user?.id && below.includes(u.role);

  return (
    <PeoplePage<User>
      about="Every account on this gateway. One that is deactivated can’t sign in at all; who works in an organization is under Members."
      one="user"
      list={signal => client.users.list(signal)}
      columns={[
        { head: 'Last sign-in', cell: u => (u.last_login_at ? <When at={u.last_login_at} as="ago" /> : <span className="muted">never</span>) },
        { head: 'Status', cell: u => <span className={`badge ${u.is_active ? 'healthy' : 'unhealthy'}`} data-testid={`user-status-${u.email}`}>{u.is_active ? 'active' : 'inactive'}</span> },
      ]}
      invite={can('invitation:send') ? req => client.users.invite(req) : undefined}
      setRole={can('user:write:any') ? (id, role) => client.users.patch(id, { role }) : undefined}
      setEmail={(id, email) => client.users.patch(id, { email })}
      // The master key may make one for anyone, the Owner included: the way back from a forgotten password.
      mayReset={u => u.is_active && (who?.kind === 'key' || mayAct(u))}
      actions={[
        {
          label: 'Deactivate',
          testid: u => `user-deactivate-${u.email}`,
          tone: 'btn-danger',
          offered: u => u.is_active && mayAct(u),
          ask: u => ({
            title: `Deactivate ${u.email}?`,
            body: 'Their sign-ins end and their API keys stop working at once. The invitations and reset links they made, and the apps they connected, are gone for good. Reactivating brings back the account and its keys.',
            action: 'Deactivate',
          }),
          run: u => client.users.patch(u.id, { is_active: false }),
          done: u => `${u.email} deactivated`,
        },
        {
          label: 'Reactivate',
          testid: u => `user-reactivate-${u.email}`,
          tone: 'btn-restore',
          offered: u => !u.is_active && mayAct(u),
          run: u => client.users.patch(u.id, { is_active: true }),
          done: u => `${u.email} reactivated`,
        },
        {
          label: 'Make owner',
          testid: u => `user-transfer-${u.email}`,
          tone: 'btn-handover',
          offered: u => can('system:transfer_owner') && u.is_active && u.role !== 'owner',
          ask: u => ({
            title: `Hand this gateway over to ${u.email}?`,
            body: 'They become its Owner, and the Owner now an Admin, at once. Only they can hand it back.',
            action: 'Transfer ownership',
            typed: u.email,
          }),
          run: async u => {
            await client.users.transferOwner({ new_owner_id: u.id });
            await refresh();
          },
          done: u => `${u.email} owns this gateway now`,
        },
      ]}
    />
  );
}
