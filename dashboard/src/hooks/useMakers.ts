import type { Filter } from '../components/FilterBar';
import { keyChoices, shortId } from '../components/requests';
import { useCan } from '../components/useCan';
import { useTenant } from '../context/tenant';
import { client } from '../sdk-client';
import { useLoad } from './useLoad';

type Choices = { value: string; label: string }[];

/** `choices` with the one an address names: out of a link it may be none of them, and `name` is what the rows found call it. */
const withNamed = (choices: Choices, id: string, name: string | null | undefined): Choices => (
  id && !choices.some(c => c.value === id) ? [...choices, { value: id, label: name ?? shortId(id) }] : choices);

/** Whose requests a list is narrowed to: the filters by key and by person, each with as many to choose from as whoever is signed in may read. */
export function useMakers(asked: { key_id: string; user_id: string }, found?: { key_name?: string | null; user_email?: string | null }) {
  const can = useCan();
  const { activeOrg } = useTenant();
  const everybodys = can('key:read:any');
  const mayKeys = everybodys || can('key:read:own');
  const mayPeople = activeOrg !== null && everybodys && can('member:read');
  const keys = useLoad(mayKeys ? 'keys' : null, signal => client.keys.list(signal));
  const people = useLoad(mayPeople ? 'people' : null, signal => client.orgs.members.list(activeOrg!, signal));
  const byKey: Filter<'key_id'> = { name: 'key_id', label: 'API key', choices: withNamed(keyChoices(keys.data ?? []), asked.key_id, found?.key_name) };
  const byPerson: Filter<'user_id'> = {
    name: 'user_id', label: 'Person', choices: withNamed((people.data ?? []).map(m => ({ value: m.user_id, label: m.email })), asked.user_id, found?.user_email),
  };
  return {
    byKey: (mayKeys || asked.key_id !== '') && byKey,
    byPerson: (mayPeople || asked.user_id !== '') && byPerson,
    error: keys.error || people.error,
    reload: () => { keys.reload(); people.reload(); },
  };
}
