import { describe, expect, it, vi } from 'vitest';
import { createCsrfToken, endsSignIn, withFreshCsrfToken } from './session-token';

const refused = (type: string) => new Response(JSON.stringify({ error: { type, message: 'no' } }), { status: 403 });

describe('the session’s CSRF token', () => {
  it('is asked for once a minute, and again after a sign-in', async () => {
    let clock = 0;
    let n = 0;
    const ask = vi.fn(async () => `token-${++n}`);
    const csrf = createCsrfToken(ask, 60_000, () => clock);
    expect(await csrf.get()).toBe('token-1');
    clock = 59_000;
    expect(await csrf.get()).toBe('token-1');
    clock = 60_000;
    expect(await csrf.get()).toBe('token-2');
    csrf.forget();
    expect(await csrf.get()).toBe('token-3');
    expect(ask).toHaveBeenCalledTimes(3);
  });

  it('never keeps the answer of a session that ended while it was asked for', async () => {
    const answers: Array<(token: string) => void> = [];
    const csrf = createCsrfToken(() => new Promise(resolve => answers.push(resolve)));
    const old = csrf.get();
    csrf.forget();
    answers[0]('the old session’s');
    expect(await old).toBe('the old session’s');
    const now = csrf.get();
    answers[1]('the new session’s');
    expect(await now).toBe('the new session’s');
  });

  it('is undefined with no session, and asked for again next time', async () => {
    const ask = vi.fn(async () => undefined);
    const csrf = createCsrfToken(ask);
    expect(await csrf.get()).toBeUndefined();
    expect(await csrf.get()).toBeUndefined();
    expect(ask).toHaveBeenCalledTimes(2);
  });
});

describe('a change refused for its token', () => {
  it('goes out once more with a fresh one', async () => {
    const seen: Array<string | null> = [];
    const send = vi.fn(async (_: RequestInfo | URL, init?: RequestInit) => {
      seen.push(new Headers(init?.headers).get('X-CSRF-Token'));
      return seen.length === 1 ? refused('csrf_error') : new Response('{}', { status: 200 });
    });
    const csrf = createCsrfToken(async () => 'fresh');
    const answer = await withFreshCsrfToken(send, csrf)('/v1/keys', { method: 'POST', headers: { 'X-CSRF-Token': 'stale' }, body: '{"name":"k"}' });
    expect(answer.status).toBe(200);
    expect(seen).toEqual(['stale', 'fresh']);
    expect(send.mock.calls[1][1]?.body).toBe('{"name":"k"}');
  });

  it('is not repeated for any other refusal, for ever, or without a session', async () => {
    const csrf = createCsrfToken(async () => 'fresh');
    const other = vi.fn(async () => refused('forbidden'));
    expect((await withFreshCsrfToken(other, csrf)('/x', { method: 'POST' })).status).toBe(403);
    expect(other).toHaveBeenCalledTimes(1);
    const always = vi.fn(async () => refused('csrf_error'));
    expect((await withFreshCsrfToken(always, csrf)('/x', { method: 'POST' })).status).toBe(403);
    expect(always).toHaveBeenCalledTimes(2);
    const signedOut = vi.fn(async () => refused('csrf_error'));
    await withFreshCsrfToken(signedOut, createCsrfToken(async () => undefined))('/x', { method: 'POST' });
    expect(signedOut).toHaveBeenCalledTimes(1);
  });
});

describe('which refusals end the sign-in', () => {
  it('only the one about the sign-in itself', () => {
    expect(endsSignIn(401, { error: { type: 'authentication_error' } })).toBe(true);
    expect(endsSignIn(401, { error: { type: 'request_error', code: 'wrong_password' } })).toBe(false);
    expect(endsSignIn(401, { error: { type: 'hook_refused', code: 'refused_by_hook' } })).toBe(false);
    expect(endsSignIn(403, { error: { type: 'authentication_error' } })).toBe(false);
    expect(endsSignIn(401, null)).toBe(false);
  });
});
