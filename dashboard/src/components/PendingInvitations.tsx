import type { PendingInvitation } from '@litegen/sdk';
import { useAction } from '../hooks/useAction';
import { useLoad } from '../hooks/useLoad';
import { client } from '../sdk-client';
import ErrorBanner from './ErrorBanner';
import RoleBadge from './RoleBadge';
import Table from './Table';
import When from './When';
import { useConfirm } from './confirm';
import { useCan } from './useCan';

/**
 * An organization's invitations not yet accepted or expired. A revoked one's
 * link opens nothing. `version` changes to read them again (after an invite).
 */
export default function PendingInvitations({ orgId, version }: { orgId: string; version: number }) {
  const canRevoke = useCan()('invitation:revoke');
  const list = useLoad(`invitations:${version}`, signal => client.orgs.invitations.list(orgId, signal));
  const change = useAction();
  const confirm = useConfirm();

  const revoke = async (inv: PendingInvitation) => {
    const yes = await confirm({
      title: `Revoke the invitation for ${inv.email}?`,
      body: 'Its link opens nothing from then on. To let them in after all, invite them again.',
      action: 'Revoke invitation',
    });
    if (yes && await change.run(() => client.orgs.invitations.revoke(orgId, inv.id), { done: `Invitation for ${inv.email} revoked` })) list.reload();
  };

  return (
    <section className="page-section">
      <h3 className="card-title">Pending invitations</h3>
      <ErrorBanner error={list.error} testid="invitations-error" onRetry={list.reload} />
      <ErrorBanner error={change.error} testid="invitation-error" />
      {list.loading && <div className="muted">Loading…</div>}
      {list.data && (
        <Table stacks testid="invitations-table" rows={list.data} idOf={inv => inv.id} rowTestid={inv => `invitation-row-${inv.email}`} emptyTestid="invitations-empty"
          empty="No pending invitations. One that is sent waits here until its link is used."
          columns={[
            { head: 'Email', cell: inv => inv.email },
            { head: 'Role', cell: inv => <RoleBadge role={inv.role} /> },
            { head: 'Invited', cell: inv => <When at={inv.created_at} as="ago" /> },
            { head: 'Expires', cell: inv => <When at={inv.expires_at} as="day" /> },
            canRevoke && {
              head: 'Actions',
              acts: true,
              cell: inv => <button type="button" className="btn btn-danger btn-small" data-testid={`invitation-revoke-${inv.email}`} disabled={change.busy} onClick={() => void revoke(inv)}>Revoke</button>,
            },
          ]} />
      )}
    </section>
  );
}
