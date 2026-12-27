import { Link, useLocation } from 'react-router-dom';
import type { ModelInfo } from '@litegen/sdk';
import { useTenant } from '../context/tenant';
import { useLoad } from '../hooks/useLoad';
import { client } from '../sdk-client';
import { neededSetting } from './model-detail';
import { useCan } from './useCan';

/** Where whoever is signed in stores a provider's key: a person their organization's, an operator's key the gateway's. '' for who may not. */
function useKeyPage(): (provider?: string) => string {
  const { who } = useTenant();
  const can = useCan();
  const page = who?.kind === 'person' && can('provider_cred:write') ? '/providers' : can('system:config') ? '/gateway?tab=providers' : '';
  return provider => (page && provider ? `${page}${page.includes('?') ? '&' : '?'}open=${encodeURIComponent(provider)}` : page);
}

/** The way to a provider's key, for whoever reads it: a link, or whom to ask. */
export function KeyLink({ provider, children, button, onStay }: {
  provider?: string;
  /** What the link says. */
  children: string;
  button?: boolean;
  /** It leads to the page that is open already: what stands over that has to go. */
  onStay?: () => void;
}) {
  const to = useKeyPage()(provider);
  const { pathname } = useLocation();
  if (!to) return <>An owner or admin of the organization can add it.</>;
  return <Link to={to} className={button ? 'btn btn-primary' : 'text-link'} onClick={to.split('?')[0] === pathname ? onStay : undefined}>{children}</Link>;
}

/** That a model can't be used here yet, what is missing, and the way to it. Nothing for one that can. */
export default function ModelUse({ model, named, testid, onStay }: {
  model: ModelInfo;
  /** What to call it, among several; or them, where what one lacks they all do. */
  named?: string;
  testid: string;
  onStay?: () => void;
}) {
  const lacksOne = !model.is_available && !!model.needs_setting;
  // Only for what a setting is called where the provider's key is stored.
  const providers = useLoad(lacksOne ? 'providers' : null, signal => client.providers.list(signal));
  if (model.is_available) return null;
  const beside = lacksOne && neededSetting(model, providers.data?.find(p => p.name === model.provider));
  return (
    <p className="note-warn" data-testid={testid}>
      {named && <><code>{named}</code>: </>}
      {beside ? <>{named ? 'not' : 'Not'} usable here yet, only on a {model.provider} key with this set beside it: {beside}.</> : <>{named ? 'not' : 'Not'} usable here yet: there is no {model.provider} key.</>}{' '}
      <KeyLink provider={model.provider} onStay={onStay}>{beside ? 'Set it' : 'Add a key'}</KeyLink>
    </p>
  );
}
