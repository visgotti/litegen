import { listsModels } from '../components/permissions';
import { useTenant } from '../context/tenant';
import { client } from '../sdk-client';
import { useLoad } from './useLoad';

/**
 * The models whoever is signed in may use where they act; with `all` every one the gateway serves, to choose from which
 * may be. Nothing is asked for an API key that may not list them.
 */
export function useModels(all = false) {
  const { who } = useTenant();
  return useLoad(listsModels(who) ? 'models' : null, signal => client.models.list(all ? { all } : {}, signal));
}
