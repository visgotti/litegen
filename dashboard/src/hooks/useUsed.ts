import { actsIn } from '../components/permissions';
import { useCan } from '../components/useCan';
import { useTenant } from '../context/tenant';
import { readSpend } from '../reads';
import { useLoad } from './useLoad';

const YEAR_MS = 365 * 86_400_000;

/**
 * The models and the providers that were asked for in the last year, to narrow a list by: a few, of the hundreds there
 * could be. In the application one acts in; `everywhere` in the whole organization (for a hosted gateway's operator, in
 * all of them). Nothing for an API key that only generates: what was asked for isn't its to read.
 */
export function useUsed(everywhere = false) {
  const { who, activeApp } = useTenant();
  const can = useCan();
  return useLoad(can('org:read') ? 'used' : null, async signal => {
    const from = new Date(Date.now() - YEAR_MS).toISOString();
    const of = async (group_by: 'model' | 'provider') => {
      const { data } = await readSpend({ group_by, from, app_id: everywhere ? undefined : actsIn(who, activeApp) ?? undefined }, signal);
      return data.flatMap(row => row.group ?? []).sort();
    };
    const [models, providers] = await Promise.all([of('model'), of('provider')]);
    return { models, providers };
  });
}
