// What the sign-in pages and Account say for the codes the server answers,
// kept free of React so it is unit-tested. A code without words of its own
// here still says that it failed, and its name.
import { isLocal } from '../api-address';
import { codeOf, errorText } from '../errors';

export type SocialProvider = 'github' | 'google';
export const PROVIDER_NAME: Record<SocialProvider, string> = { github: 'GitHub', google: 'Google' };

/** The social sign-ins a page offers, of those the server is set up for. */
export function socialProviders(enabled: readonly string[]): SocialProvider[] {
  return (['github', 'google'] as const).filter(p => enabled.includes(p));
}

/** Where a social sign-in was going when it was refused. */
export type SocialErrand = 'sign-in' | 'invitation' | 'connect';

const REFUSED: Record<string, string> = {
  access_denied: 'You cancelled the sign-in, so nothing changed.',
  sign_in_expired: 'That sign-in took too long, or was finished in another browser. Try again.',
  oauth_not_configured: "This gateway isn’t set up for that sign-in. Use another way in, or tell its operator.",
  oauth_upstream_error: "GitHub or Google didn’t answer as expected. Try again in a moment.",
  no_verified_email: 'That GitHub or Google account has no verified email address. Verify one there, then try again.',
  account_exists: 'An account here has this address. Sign in the way you did before, then connect GitHub or Google under Account.',
  account_not_invited: 'No account here has that email, and new people join by invitation. Ask an admin to invite you.',
  email_password_account: 'The account with that email signs in with a password. Sign in with it, then connect GitHub or Google under Account.',
  account_inactive: 'This account is deactivated. Ask an admin of your organization.',
  invalid_email: "The email address GitHub or Google gave can’t be used here.",
  server_error: 'Something went wrong on the server. Try again.',
  provider_in_use: 'That GitHub or Google account is already connected to another account here.',
  invitation_invalid: 'This invitation is no longer valid (already used or expired).',
  invitation_revoked: 'Whoever sent this invitation may no longer invite to this role. Ask for a new invitation.',
};

/** What a code reads as when it means something else there. */
const HERE: Partial<Record<SocialErrand, Record<string, string>>> = {
  invitation: {
    account_exists: 'An account here has this address. Sign in the way you did before, then join.',
    email_mismatch: "That account’s email does not match this invitation. Sign in with the invited email.",
    email_password_account: 'This address belongs to an account with a password. Sign in with it, then join.',
  },
  connect: {
    access_denied: 'You cancelled, so nothing was connected.',
    email_mismatch: "That GitHub or Google account’s email isn’t this account’s, so it wasn’t connected.",
  },
};

/** The sentence for a refused GitHub or Google sign-in, from the code in the address. */
export function socialRefusal(code: string, errand: SocialErrand = 'sign-in'): string {
  const failed = errand === 'connect' ? "GitHub or Google couldn’t be connected" : errand === 'invitation' ? 'Could not accept this invitation' : 'Sign-in failed';
  return HERE[errand]?.[code] ?? REFUSED[code] ?? `${failed} (${code}). Try again.`;
}

/** Why signing up failed. */
export function signupRefusal(e: unknown): string {
  switch (codeOf(e)) {
    case 'email_taken': return 'That email already has an account. Sign in instead.';
    case 'signup_closed': return 'Sign-up is closed here. Ask an admin to invite you.';
    default: return errorText(e);
  }
}

/** Why a sign-in that the server took was gone at the next request: the browser kept no cookie of it. */
export function notKept({ protocol, hostname, origin }: Pick<Location, 'protocol' | 'hostname' | 'origin'>): string {
  // On the computer itself the server's cookies do without HTTPS.
  if (protocol === 'https:' || isLocal(hostname)) return "Your browser didn’t keep the sign-in. Allow cookies for this site, then try again.";
  return `Your browser didn’t keep the sign-in, because this page came over plain HTTP. Open it over HTTPS, or on the computer it runs on at http://localhost. `
    + `On a network you trust, whoever runs this gateway can start it with LITEGEN__SERVER__PUBLIC_BASE_URL=${origin}.`;
}

/** Why signing in with a password failed. */
export function loginRefusal(e: unknown): string {
  return codeOf(e) === 'invalid_credentials' ? 'Invalid email or password' : errorText(e);
}

/** Why GitHub or Google couldn't be taken off the account, and what to do first. `enabled` are the ones this gateway has. */
export function disconnectRefusal(e: unknown, provider: SocialProvider, enabled: readonly string[]): string {
  if (codeOf(e) !== 'last_sign_in_method') return errorText(e);
  const other = socialProviders(enabled).find(p => p !== provider);
  const only = `${PROVIDER_NAME[provider]} is the only way you can sign in.`;
  const password = 'an admin of your organization can make you a link for it, or for its Owner whoever runs this gateway';
  return other ? `${only} Connect ${PROVIDER_NAME[other]} first, or set a password: ${password}.` : `${only} Set a password first: ${password}.`;
}
