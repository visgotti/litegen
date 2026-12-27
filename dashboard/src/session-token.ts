// The two things a session needs from the dashboard's client, kept free of
// the browser so they are unit-tested: its CSRF token, and telling the refusal
// that ends it from every other 401.

export interface CsrfToken {
  /** The session's token, asked for at most once a minute; undefined with no session. */
  get(): Promise<string | undefined>;
  /** Another session starts, or this one ended: ask again. */
  forget(): void;
}

export function createCsrfToken(ask: () => Promise<string | undefined>, ttlMs = 60_000, now: () => number = Date.now): CsrfToken {
  let kept: { token: string; at: number } | null = null;
  // An answer asked for before a `forget` belongs to the session left behind.
  let session = 0;
  return {
    async get() {
      if (kept && now() - kept.at < ttlMs) return kept.token;
      const asked = session;
      const token = await ask().catch(() => undefined);
      if (token && asked === session) kept = { token, at: now() };
      return token;
    },
    forget() {
      kept = null;
      session += 1;
    },
  };
}

const errorType = (body: unknown): unknown => (body as { error?: { type?: unknown } } | null | undefined)?.error?.type;

/**
 * `send`, except that a change refused for its CSRF token is sent once more
 * with a fresh one: a sign-in over a live session starts another session,
 * and the token kept from the first is no longer its own.
 */
export function withFreshCsrfToken(send: typeof fetch, csrf: CsrfToken): typeof fetch {
  return async (input, init) => {
    const answer = await send(input, init);
    if (answer.status !== 403 || errorType(await answer.clone().json().catch(() => null)) !== 'csrf_error') return answer;
    csrf.forget();
    const token = await csrf.get();
    if (!token) return answer;
    const headers = new Headers(init?.headers);
    headers.set('X-CSRF-Token', token);
    return send(input, { ...init, headers });
  };
}

/**
 * Whether a refusal says the sign-in itself is no good: the session ended, or
 * the API key was revoked or expired. Other 401s are about one request (a
 * hook's refusal, a password typed wrong) and end nothing.
 */
export function endsSignIn(status: number, body: unknown): boolean {
  return status === 401 && errorType(body) === 'authentication_error';
}
