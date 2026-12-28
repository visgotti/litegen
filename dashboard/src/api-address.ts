// Where the API is, for everything the pages show to copy, and for the links
// they are given. Kept free of React so it is unit-tested.

const parsed = (address: string): URL | null => (URL.canParse(address) ? new URL(address) : null);

/** A name that means, on every computer, that computer. */
export const isLocal = (host: string) => /^(localhost|.+\.localhost|127(\.\d+){3}|0\.0\.0\.0|\[::1?\])$/.test(host);

/** Numbers and names of a network of one's own. */
const isPrivate = (host: string) => (/^\d+(\.\d+){3}$/.test(host)
  ? /^(10|192\.168|169\.254|172\.(1[6-9]|2\d|3[01]))\./.test(host)
  : /^\[f([cd]|e80)/.test(host) || !/[.:]/.test(host) || /\.(local|lan|internal|home\.arpa)$/.test(host));

/** Whether `address` opens on the reader's own computer only: on any other it means that one. */
export const opensHereOnly = (address: string): boolean => isLocal(parsed(address)?.hostname ?? '');

/** Whether `address` names the reader's own computer on a page that came from another one: there it leads nowhere. */
export function onlyFromHere(address: string, page: Pick<URL, 'hostname'>): boolean {
  return opensHereOnly(address) && !isLocal(page.hostname);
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

/**
 * `link`, where it leads to something the gateway serves itself (`{named}/v1/…`, a stored file's), at `address` instead of
 * the one the gateway names as its own. A bucket's, a CDN's or a vendor's link stays as it is.
 */
export function linkAt(address: string, link: string, named: string | undefined): string {
  const own = named && `${named.replace(/\/+$/, '')}/v1/`;
  return own && link.startsWith(own) ? `${address}/v1/${link.slice(own.length)}` : link;
}

/**
 * The link to `path` of this dashboard for somebody else: an invitation's, a password reset's. It is the page's own, since
 * the dashboard can be at another host than the API, whose address `made` begins with. But where the page is open on the
 * gateway's own computer its address leads nobody else there, and `made` is the one to give if others can reach that.
 */
export function linkToGive(path: string, made: string | null | undefined, page: Pick<URL, 'origin' | 'hostname'>): string {
  return made && parsed(made) && isLocal(page.hostname) && !opensHereOnly(made) ? made : `${page.origin}${path}`;
}
