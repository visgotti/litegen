import { describe, expect, it } from 'vitest';
import { disconnectRefusal, loginRefusal, notKept, signupRefusal, socialProviders, socialRefusal } from './sign-in-words';

const refusal = (status: number, code: string, message: string, retryAfterMs?: number) => Object.assign(new Error(message), { status, code, retryAfterMs });

describe('sign-in words', () => {
  it('tells a taken email from a closed sign-up: both are 409', () => {
    expect(signupRefusal(refusal(409, 'email_taken', 'An account with that email already exists'))).toMatch(/already has an account/);
    expect(signupRefusal(refusal(409, 'signup_closed', 'Signup is closed: users already exist'))).toMatch(/closed/);
    expect(signupRefusal(refusal(400, 'password_too_short', 'at least 12 characters'))).toBe('at least 12 characters');
  });

  it('says how long a lockout lasts, never its code', () => {
    const said = loginRefusal(refusal(429, 'locked_out', 'Too many failed login attempts. Try again later.', 900_000));
    expect(said).toBe('Too many failed login attempts. Try again in about 15 minutes.');
    expect(said).not.toContain('locked_out');
    expect(loginRefusal(refusal(401, 'invalid_credentials', 'x'))).toBe('Invalid email or password');
  });

  it('says why a sign-in was gone at once: plain HTTP names the setting for it, HTTPS the cookies', () => {
    const plain = notKept(new URL('http://10.1.2.3:4000/login'));
    expect(plain).toMatch(/plain HTTP/);
    expect(plain).toContain('LITEGEN__SERVER__PUBLIC_BASE_URL=http://10.1.2.3:4000');
    expect(notKept(new URL('https://app.example.com/login'))).toMatch(/Allow cookies/);
  });

  it('sends nobody to localhost who is there already', () => {
    for (const here of ['http://localhost:4000/login', 'http://127.0.0.1:4000/login']) {
      expect(notKept(new URL(here)), here).toMatch(/Allow cookies/);
      expect(notKept(new URL(here)), here).not.toMatch(/plain HTTP/);
    }
  });

  it('has words for every code a social sign-in comes back with, by what it was for', () => {
    for (const code of ['access_denied', 'sign_in_expired', 'oauth_not_configured', 'oauth_upstream_error', 'no_verified_email',
      'account_not_invited', 'account_exists', 'email_password_account', 'account_inactive', 'invalid_email', 'server_error']) {
      expect(socialRefusal(code), code).not.toContain(code);
    }
    expect(socialRefusal('account_exists')).toMatch(/An account here has this address.*then connect GitHub or Google under Account/);
    expect(socialRefusal('account_exists', 'invitation')).toMatch(/An account here has this address.*then join/);
    expect(socialRefusal('email_password_account', 'invitation')).toMatch(/Sign in with it, then join/);
    expect(socialRefusal('email_mismatch', 'connect')).toMatch(/isn’t this account’s/);
    expect(socialRefusal('provider_in_use', 'connect')).toMatch(/another account/);
  });

  it('still says so for a code it does not know', () => {
    expect(socialRefusal('something_new')).toBe('Sign-in failed (something_new). Try again.');
    expect(socialRefusal('something_new', 'connect')).toMatch(/couldn’t be connected \(something_new\)/);
  });

  it('says what to do first when a social sign-in is the only way in', () => {
    const only = refusal(409, 'last_sign_in_method', 'the only way');
    expect(disconnectRefusal(only, 'github', ['github', 'google'])).toMatch(/GitHub is the only way .* Connect Google first, or set a password/);
    expect(disconnectRefusal(only, 'github', ['github']), 'no other to connect here').toMatch(/only way .* Set a password first/);
    expect(disconnectRefusal(only, 'github', ['github']), 'an Owner has no admin above them').toMatch(/for its Owner whoever runs this gateway/);
    expect(disconnectRefusal(refusal(404, 'not_connected', 'GitHub is not connected'), 'github', [])).toBe('GitHub is not connected');
  });

  it('offers only the providers the server is set up for', () => {
    expect(socialProviders(['google', 'gitlab'])).toEqual(['google']);
  });
});
