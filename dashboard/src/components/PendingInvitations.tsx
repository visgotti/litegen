import type { PendingInvitation } from '@litegen/sdk';
import { useAction } from '../hooks/useAction';
import { useLoad } from '../hooks/useLoad';
import { client } from '../sdk-client';
import ErrorBanner from './ErrorBanner';
import RoleBadge from './RoleBadge';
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
      <h3>Pending invitations</h3>
      <ErrorBanner error={list.error} testid="invitations-error" onRetry={list.reload} />
      <ErrorBanner error={change.error} testid="invitation-error" />
      {list.loading && <div className="mg-muted">Loading…</div>}
      {list.data && (
        <div className="table-container" data-testid="invitations-table">
          <table>
            <thead><tr><th>Email</th><th>Role</th><th>Invited</th><th>Expires</th>{canRevoke && <th>Actions</th>}</tr></thead>
            <tbody>
              {list.data.map(inv => (
                <tr key={inv.id} data-testid={`invitation-row-${inv.email}`}>
                  <td>{inv.email}</td>
                  <td><RoleBadge role={inv.role} /></td>
                  <td>{new Date(inv.created_at).toLocaleString()}</td>
                  <td>{new Date(inv.expires_at).toLocaleString()}</td>
                  {canRevoke && (
                    <td>
                      <button type="button" className="btn btn-danger btn-small" data-testid={`invitation-revoke-${inv.email}`} disabled={change.busy} onClick={() => void revoke(inv)}>Revoke</button>
                    </td>
                  )}
                </tr>
              ))}
              {list.data.length === 0 && <tr><td colSpan={5} className="empty-row" data-testid="invitations-empty">No pending invitations.</td></tr>}
            </tbody>
          </table>
        </div>
      )}
    </section>
  );
}
