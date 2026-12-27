import { describe, expect, it } from 'vitest';
import { codeOf, errorText, retryWaitMs, statusOf, waitText } from './errors';

/** An SDK error as `LiteGenAPIError` carries it (fields duck-typed). */
const refusal = (status: number, code: string, message: string, retryAfterMs?: number) =>
  Object.assign(new Error(message), { status, type: 'api_error', code, retryAfterMs });

describe('what a failed call says', () => {
  it("is the server's own words", () => {
    expect(errorText(refusal(400, 'prompt_required', 'prompt is required'))).toBe('prompt is required');
    expect(statusOf(refusal(409, 'email_taken', 'x'))).toBe(409);
    expect(codeOf(refusal(409, 'email_taken', 'x'))).toBe('email_taken');
  });

  it('is that LiteGen did not answer, for a network failure in any browser', () => {
    for (const words of ['Failed to fetch', 'NetworkError when attempting to fetch resource.', 'Load failed']) {
      expect(errorText(new TypeError(words)), words).toMatch(/Can't reach LiteGen/);
    }
    expect(statusOf(new TypeError('Failed to fetch'))).toBeUndefined();
    expect(errorText('odd')).toBe('odd');
  });

  it('names the status when the refusal has no words (an empty HTTP/2 status line)', () => {
    expect(errorText(refusal(502, '502', ''))).toBe('LiteGen answered 502.');
  });
});

describe('a refusal that asks for a wait', () => {
  // Every deployment of a model route is cooling down: no vendor was called,
  // and Retry-After says when the first one is asked again.
  const coolingDown = refusal(503, 'circuit_open', "every deployment of 'mock/image-gen' is cooling down", 2500);

  it('says when to try again', () => {
    expect(retryWaitMs(coolingDown)).toBe(2500);
    expect(errorText(coolingDown)).toBe("every deployment of 'mock/image-gen' is cooling down. Try again in 3 seconds.");
    expect(errorText(refusal(429, 'locked_out', 'Too many failed login attempts.', 840_000))).toBe('Too many failed login attempts. Try again in about 14 minutes.');
  });

  it('does not say it twice', () => {
    const limited = refusal(429, 'rate_limit_exceeded', 'Rate limit exceeded. Retry after 12 seconds.', 12_000);
    expect(errorText(limited)).toBe('Rate limit exceeded. Retry after 12 seconds.');
  });

  it('is any 503 or 429 that names its wait, and nothing else', () => {
    expect(retryWaitMs(refusal(429, 'rate_limited', 'slow down', 1000))).toBe(1000);
    expect(retryWaitMs(refusal(503, 'server_at_capacity', 'busy', 1000))).toBe(1000);
    expect(retryWaitMs(refusal(503, 'circuit_open', 'cooling'))).toBeUndefined();
    expect(retryWaitMs(refusal(400, 'prompt_required', 'prompt is required', 1000))).toBeUndefined();
    expect(retryWaitMs(new TypeError('Failed to fetch'))).toBeUndefined();
  });

  it('counts seconds up to a minute and a half, then minutes', () => {
    expect(waitText(400)).toBe('1 second');
    expect(waitText(90_000)).toBe('90 seconds');
    expect(waitText(91_000)).toBe('about 2 minutes');
  });
});
