import { shortId } from '../components/requests';
import { useTenant } from '../context/tenant';
import type { RequestRow } from '../reads';
import { client } from '../sdk-client';
import { useLoad } from './useLoad';

/**
 * For whoever runs a hosted gateway and acts in no organization of it: the organizations there are, by name. For
 * everybody else `operator` is false, and nothing is asked.
 */
export function useOrgs() {
  const { who } = useTenant();
  const operator = who?.kind === 'key' && who.operator && !who.org;
  // The newest five hundred: another one is there by its id.
  const orgs = useLoad(operator ? 'orgs' : null, async signal => (await client.admin.orgLimits.listPage({}, signal)).data);
  const names = new Map(orgs.data?.map(o => [o.org_id, o.name]));
  const nameOf = (id: string) => names.get(id) ?? shortId(id);
  const placeOf = (r: RequestRow) => ('org_id' in r && r.org_id ? r.org_name ?? nameOf(r.org_id) : '—');
  return {
    operator,
    choices: [...names].map(([value, label]) => ({ value, label })).sort((a, b) => a.label.localeCompare(b.label)),
    nameOf,
    /** For a list of requests: a column that says whose organization's each is. */
    place: operator ? { head: 'Organization', of: placeOf } : undefined,
    error: orgs.error,
    reload: orgs.reload,
  };
}
