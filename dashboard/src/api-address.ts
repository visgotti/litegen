// Where the API is, for everything the pages show to copy, kept free of React
// so it is unit-tested.

const parsed = (address: string): URL | null => (URL.canParse(address) ? new URL(address) : null);

/** A name that means, on every computer, that computer. */
export const isLocal = (host: string) => /^(localhost|.+\.localhost|127(\.\d+){3}|0\.0\.0\.0|\[::1?\])$/.test(host);

/** Numbers and names of a network of one's own. */
const isPrivate = (host: string) => (/^\d+(\.\d+){3}$/.test(host)
  ? /^(10|192\.168|169\.254|172\.(1[6-9]|2\d|3[01]))\./.test(host)
  : /^\[f([cd]|e80)/.test(host) || !/[.:]/.test(host) || /\.(local|lan|internal|home\.arpa)$/.test(host));

/** Whether `address` names the reader's own computer on a page that came from another one: there it leads nowhere. */
export function onlyFromHere(address: string, page: Pick<URL, 'hostname'>): boolean {
  return isLocal(parsed(address)?.hostname ?? '') && !isLocal(page.hostname);
}

/** Whether a service on the internet could call `address`: HTTPS, and no name or number of a network of one's own. */
export function publicAddress(address: string): boolean {
  const url = parsed(address);
  return url?.protocol === 'https:' && !isLocal(url.hostname) && !isPrivate(url.hostname);
}

/**
 * The address programs reach the API at: the one the gateway names as its own
 * (`api_url` of `GET /v1/auth/config`), else the one this page calls itself.
 * A gateway that was never told its public address names 127.0.0.1. Where that
 * leads nowhere, the page's own is the one that works.
 */
export function apiAddress(named: string | undefined, called: string, page: Pick<URL, 'hostname'>): string {
  return (named && !onlyFromHere(named, page) ? named : called).replace(/\/+$/, '');
}
