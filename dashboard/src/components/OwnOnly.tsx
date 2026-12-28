import { useTenant } from '../context/tenant';
import { useCan } from './useCan';

/** Over a list of which only one person's own is shown: whose it is, and that a role which asks for nothing has no requests. An API key finds what the person it belongs to may. */
export default function OwnOnly({ all, what }: { all: boolean; what: 'requests' | 'generations' | 'API keys' }) {
  const { who } = useTenant();
  const asks = useCan()('generation:create');
  if (all || !who) return null;
  return (
    <p className="hint" data-testid="own-only-note">
      {who.kind === 'key' ? `These are the ${what} of whoever this key belongs to, signed in or with any key of theirs. A key of an owner or admin finds everyone’s.`
        : what === 'API keys' ? 'These are your own API keys. An owner or admin sees everyone’s.'
          : asks ? `These are your own ${what}, signed in or with an API key of yours. An owner or admin sees everyone’s.`
            : 'Your role makes no requests, so there are none of yours here. An owner or admin sees everyone’s.'}
    </p>
  );
}
