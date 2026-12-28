import { useContext, useMemo } from 'react';
import { apiAddress, linkAt } from '../api-address';
import { TenantContext } from '../context/tenant';
import { API_BASE } from '../sdk-client';

/** What the gateway names as its own address; undefined until it has said, and where there is no gateway: in a story. */
const useNamed = () => useContext(TenantContext)?.config.api_url;

/** The address programs reach the API at, to show and to copy: `{address}/v1/images/generations`. */
export function useApiAddress(): string {
  return apiAddress(useNamed(), API_BASE, window.location);
}

/**
 * A link to a stored file, which begins with the address the gateway names: `here` as this page fetches it, from where it
 * calls the API itself, since it may not read another origin; and `given` as a person opens it or hands it on.
 */
export function useFileLinks(): { here: (link: string) => string; given: (link: string) => string } {
  const named = useNamed();
  const address = useApiAddress();
  return useMemo(() => ({ here: link => linkAt(API_BASE, link, named), given: link => linkAt(address, link, named) }), [named, address]);
}
