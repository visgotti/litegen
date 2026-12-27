import { onlyFromHere } from '../api-address';
import { useTenant } from '../context/tenant';
import { API_BASE } from '../sdk-client';
import { useCan } from './useCan';

/**
 * Said where the gateway was never told the address people open it at: the
 * links to files and the MCP addresses it hands out then lead to whoever's own
 * computer they are opened on.
 */
export default function AddressNotice() {
  const { config } = useTenant();
  const can = useCan();
  if (!config.api_url || !onlyFromHere(config.api_url, window.location)) return null;
  return (
    <p className="notice notice-warn page-notice" data-testid="address-notice">
      You opened this gateway at {API_BASE}, but the links to files and the MCP addresses it hands out begin with {config.api_url}, which works on its own
      computer only.{' '}
      {can('system:config')
        ? <>Start it with <code className="select-all">LITEGEN__SERVER__PUBLIC_BASE_URL={API_BASE}</code>.</>
        : 'Whoever runs it can set its public address.'}
    </p>
  );
}
