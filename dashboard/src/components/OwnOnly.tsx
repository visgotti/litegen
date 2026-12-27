import { useTenant } from '../context/tenant';
import { useCan } from './useCan';

/** Over a list of which a person is shown only their own: whose it is, and that a role which asks for nothing has no requests. */
export default function OwnOnly({ all, what }: { all: boolean; what: 'requests' | 'generations' | 'API keys' }) {
  const { who } = useTenant();
  const asks = useCan()('generation:create');
  // An API key isn't somebody whose own these could be: the server gives it its application's.
  if (all || who?.kind !== 'person') return null;
  return (
    <p className="mg-hint" data-testid="own-only-note">
      {what === 'API keys' ? 'These are your own API keys.'
        : asks ? `These are your own ${what}, signed in or with an API key of yours.`
          : 'Your role makes no requests, so there are none of yours here.'} An owner or admin sees everyone&apos;s.
    </p>
  );
}
