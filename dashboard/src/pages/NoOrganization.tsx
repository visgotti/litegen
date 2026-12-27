import { Link } from 'react-router-dom';
import NewOrganization from '../components/NewOrganization';
import { useTenant } from '../context/tenant';
import '../management.css';

/**
 * For a signed-in person who belongs to no organization (removed from their
 * only one, or its org deleted). Such a person acts nowhere, so this page
 * offers what still works: making an organization, joining one through an
 * invitation link, and their own account; on a single-tenant gateway only
 * the second of these.
 */
export default function NoOrganization() {
  const { hosted } = useTenant();
  if (hosted === false) {
    return (
      <div data-testid="no-org" style={{ maxWidth: 560 }}>
        <h2 className="page-title">You are not in an organization</h2>
        <p className="mg-hint" data-testid="no-org-invitation">
          Your account belongs to no organization, so there is nothing to read or change here. To join again, ask an owner or admin of this
          gateway for an invitation and open the link: you join with this account.
        </p>
      </div>
    );
  }
  return (
    <div data-testid="no-org" style={{ maxWidth: 560 }}>
      <h2 className="page-title">You are not in an organization</h2>
      <p className="mg-hint">
        Your account belongs to no organization, so there is nothing to read or change here yet. Make an organization
        of your own, or join one through an invitation.
      </p>
      <NewOrganization tid="no-org" />
      <p className="mg-hint" data-testid="no-org-invitation">
        To join an organization that exists, ask it for an invitation and open the link: you join with this account.
      </p>
      <p className="mg-hint">Your password and sign-ins are under <Link className="text-link" to="/account">Account</Link>.</p>
    </div>
  );
}
