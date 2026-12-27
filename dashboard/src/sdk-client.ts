import { LiteGenClient, type LiteGenClientOptions } from '@litegen/sdk';
import type { Who } from './components/permissions';
import { statusOf } from './errors';
import { createCsrfToken, endsSignIn, withFreshCsrfToken } from './session-token';

// ─── An API key as the sign-in ──────────────────────────────────────────────

const KEY = 'litegen_api_key';

export function getApiKey(): string {
  return localStorage.getItem(KEY) ?? '';
}

export function setApiKey(key: string): void {
  localStorage.setItem(KEY, key);
}

export function clearApiKey(): void {
  localStorage.removeItem(KEY);
}

// ─── The clients ────────────────────────────────────────────────────────────

/** What the page's own server says of where the API is, if it is litegen: beside the page, whatever address this was built for. */
const served = document.querySelector('meta[name="litegen-api"]')?.getAttribute('content');

/** Where the API is: `https://app.litegen.ai/api` in production. */
export const API_BASE = served ? new URL(served, window.location.origin).href.replace(/\/+$/, '') : __LITEGEN_API_BASE__;

/** The session's CSRF token. A sign-in starts another session: forget it. */
export const csrf = createCsrfToken(async () => (await sessionClient.auth.csrf()).csrf_token);

/** Raised when a request was refused for the sign-in it was made with. */
export const SIGN_IN_ENDED = 'litegen:sign-in-ended';

const options: LiteGenClientOptions = {
  baseUrl: API_BASE,
  getAuthToken: () => getApiKey() || undefined,
  // The session cookie goes along with every request.
  credentials: 'include',
  // Only a session's changes carry a CSRF token.
  getCsrfToken: async () => (getApiKey() ? undefined : csrf.get()),
  fetch: withFreshCsrfToken((input, init) => fetch(input, init), csrf),
  onError: (status, body) => {
    if (endsSignIn(status, body)) window.dispatchEvent(new Event(SIGN_IN_ENDED));
  },
};

/** The API, as whoever is signed in, acting in the active organization and application. A page shows its own refusals. */
export const client = new LiteGenClient(options);

/**
 * The same, staying in the organization and application acted in now, whatever
 * is chosen later: for a page whose addresses name neither. A save asks for what
 * is stored first, and somebody may have gone on to another by the time it
 * writes. `but` is what is to be different.
 */
export const clientHere = (but: LiteGenClientOptions = {}): LiteGenClient => (
  new LiteGenClient({ ...options, activeOrgId: client.getActiveOrgId(), activeAppId: client.getActiveAppId(), ...but }));

/**
 * The same with no organization named, for `GET /v1/auth/me`: it lists every
 * org the person belongs to, while a request naming one they have left (which
 * this browser stored as active) is refused, as if they were signed out. Its
 * refusals are answers to who asked, and raise nothing.
 */
export const sessionClient = new LiteGenClient({ ...options, onError: undefined });

/**
 * Leave for GitHub or Google, to come back signed in. A kept API key is
 * forgotten, as a sign-in by password forgets it: it would go on being the
 * sign-in, over the account's.
 */
export function leaveToSignIn(provider: string, query: { next: string; invite?: string }): void {
  clearApiKey();
  window.location.href = `${API_BASE}/v1/auth/oauth/${provider}/start?${new URLSearchParams(query)}`;
}

/** End the session this browser holds, if it holds one. */
export async function endSession(): Promise<void> {
  try {
    await sessionClient.auth.logout();
  } catch (e) {
    if (statusOf(e) !== 401) throw e; // 401: there was none
  }
  csrf.forget();
}

/** What the server says of an API key, asked with the key itself. Throws its refusal for one that is no good. */
export async function whoIsKey(key: string): Promise<Who> {
  const asKey = new LiteGenClient({ baseUrl: API_BASE, apiKey: key });
  return { kind: 'key', ...await asKey.keys.current() };
}
