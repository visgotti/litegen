import { client } from '../sdk-client';
import { useLoad } from './useLoad';

/** The models whoever is signed in may use where they act. */
export const useModels = () => useLoad('models', signal => client.models.list({}, signal));
