import { useCan } from '../components/useCan';
import { client } from '../sdk-client';
import { useLoad } from './useLoad';

/** Whether the gateway has an address to send its alerts to; undefined for whoever may not read its settings, and until they are read. */
export function useAlerts(): boolean | undefined {
  const can = useCan();
  const settings = useLoad(can('system:config') ? 'settings' : null, signal => client.admin.settings.get(signal));
  return settings.data && !!settings.data.settings.alert_webhook_url;
}
