import { useNavigate } from 'react-router-dom';
import { useTenant } from '../context/tenant';

/** A name in the page's head, and what it is the name of. */
export function HeadFact({ what, name, testid }: { what: string; name: string; testid?: string }) {
  return <span className="head-fact">{what} <strong data-testid={testid} title={name}>{name}</strong></span>;
}

/** One of several to act in; the only one stands there by its name. */
function Switcher({ what, testid, value, among, onPick }: {
  what: string;
  testid: string;
  value: string | null;
  among: ReadonlyArray<{ id: string; name: string }>;
  onPick: (id: string) => void;
}) {
  if (among.length === 1) return <HeadFact what={what} name={among[0].name} testid={testid} />;
  return (
    <label className="head-fact">
      {what}
      <select className="input" data-testid={testid} value={value ?? ''} onChange={e => onPick(e.target.value)}>
        {among.map(({ id, name }) => <option key={id} value={id}>{name}</option>)}
      </select>
    </label>
  );
}

/** The organization and application every page acts in. For people: an API key names neither. */
export default function OrgSwitcher() {
  const { orgs, activeOrg, activeApp, apps, switching, switchOrg, switchApp } = useTenant();
  const navigate = useNavigate();
  if (orgs.length === 0) return null;

  // The page starts afresh: its filters and page number were about the
  // organization or application left behind. The address itself says which page
  // that is: one picked in the menu a moment ago may not be drawn yet.
  const leaveFilters = () => navigate(window.location.pathname, { replace: true });

  return (
    <>
      <Switcher what="Organization" testid="org-switcher" value={activeOrg} among={orgs} onPick={id => { leaveFilters(); void switchOrg(id); }} />
      {apps.length > 0 ? <Switcher what="Application" testid="app-switcher" value={activeApp} among={apps} onPick={id => { leaveFilters(); switchApp(id); }} />
        : <HeadFact what="Application" name={switching ? 'Loading…' : 'none'} testid="app-switcher" />}
    </>
  );
}
