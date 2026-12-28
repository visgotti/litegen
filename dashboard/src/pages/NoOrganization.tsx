import { Link } from 'react-router-dom';
import NewOrganization from '../components/NewOrganization';
import PageHead from '../components/PageHead';
import { useTenant } from '../context/tenant';

/**
 * For a signed-in person who belongs to no organization (removed from their
 * only one, or its org deleted). Such a person acts nowhere, so this page
 * offers what still works: making an organization, joining one through an
 * invitation link, and their own account; on a single-tenant gateway only
 * the second of these.
 */
export default function NoOrganization() {
  const { hosted } = useTenant();
  const own = hosted !== false;
  return (
    <div data-testid="no-org" className="narrow">
      <PageHead about={own ? 'Your account belongs to none, so there is nothing to read or change here yet. Make one of your own, or join one through an invitation.'
        : 'Your account belongs to none, so there is nothing to read or change here.'} />
      {own && <NewOrganization tid="no-org" />}
      <p className="hint" data-testid="no-org-invitation">
        {own ? 'To join an organization that exists, ask it for an invitation and open the link: you join with this account.'
          : 'To join again, ask an owner or admin of this gateway for an invitation and open the link: you join with this account.'}
      </p>
      {own && <p className="hint">Your password and sign-ins are under <Link to="/account">Account</Link>.</p>}
    </div>
  );
}
