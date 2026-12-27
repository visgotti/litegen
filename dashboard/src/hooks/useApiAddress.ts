import { apiAddress } from '../api-address';
import { useTenant } from '../context/tenant';
import { API_BASE } from '../sdk-client';

/** The address programs reach the API at, to show and to copy: `{address}/v1/images/generations`. */
export function useApiAddress(): string {
  const { config } = useTenant();
  return apiAddress(config.api_url, API_BASE, window.location);
}
