import PeoplePage from '../components/PeoplePage';
import { outranks } from '../components/permissions';
import { useCan } from '../components/useCan';
import { useTenant } from '../context/tenant';
import { client } from '../sdk-client';

/** The people of the active organization, and what the signed-in one may do to each. */
export default function Members() {
  const { who, user, orgs, activeOrg, refresh } = useTenant();
  const can = useCan();
  const org = activeOrg!; // a person's page: they act in one
  const name = orgs.find(o => o.id === org)?.name ?? org;
  const below = outranks(who);

  return (
    <PeoplePage
      title="Members"
      about={`The people of the organization ${name}, and what each may do in it.`}
      one="member"
      list={async signal => (await client.orgs.members.list(org, signal)).map(m => ({ id: m.user_id, email: m.email, role: m.role }))}
      invite={can('member:invite') ? req => client.orgs.members.invite(org, req) : undefined}
      setRole={can('member:write') ? (id, role) => client.orgs.members.updateRole(org, id, { role }) : undefined}
      mayReset={p => can('member:write') && below.includes(p.role)}
      actions={[
        {
          label: 'Transfer owner',
          testid: p => `member-transfer-${p.email}`,
          tone: 'btn-handover',
          offered: p => can('org:transfer_owner') && p.role !== 'owner',
          ask: p => ({
            title: `Hand ${name} over to ${p.email}?`,
            body: 'They become its Owner and you an Admin, at once. Only they can hand it back.',
            action: 'Transfer ownership',
            typed: name,
          }),
          run: async p => {
            await client.orgs.transferOwner(org, { new_owner_user_id: p.id });
            await refresh();
          },
          done: p => `${p.email} owns ${name} now`,
        },
        {
          label: 'Remove',
          testid: p => `member-remove-${p.email}`,
          tone: 'btn-danger',
          offered: p => can('member:remove') && p.id !== user?.id && below.includes(p.role),
          ask: p => ({
            title: `Remove ${p.email} from ${name}?`,
            body: 'They lose access to it at once, and so do the API keys they own here. Invitations they sent are revoked. Coming back takes a new invitation.',
            action: 'Remove member',
          }),
          run: p => client.orgs.members.remove(org, p.id),
          done: p => `${p.email} removed`,
        },
        {
          label: 'Leave',
          testid: () => 'member-leave',
          tone: 'btn-danger',
          // The Owner hands the organization over first.
          offered: p => p.id === user?.id && p.role !== 'owner',
          ask: () => ({
            title: `Leave ${name}?`,
            body: 'You lose access to it at once, and so do the API keys you own here. Coming back takes a new invitation.',
            action: 'Leave organization',
          }),
          run: async p => {
            await client.orgs.members.remove(org, p.id);
            await refresh();
          },
          done: () => `You left ${name}`,
        },
      ]}
    />
  );
}
