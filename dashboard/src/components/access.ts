// What litegen does with stored outputs (docs/storage-access.md): whether it
// keeps them, for how long, and who may open them. The form behind the app's
// access panel and the gateway's settings, kept free of React so it is
// unit-tested. Its ranges are the server's: the gateway's settings serve them
// (`GatewaySettingsView.limits`); where none are served, a whole number goes
// as typed and the server's 400 says its range.
import type { AccessSettings, AppAccessSettings, PutAppAccessRequest, SettingRange } from '@litegen/sdk';
import { wholeIn } from '../numbers';

/** What a gateway does with files. `local_store_days`: how long its own disk keeps them while nobody has set a time; null once somebody did, and where a bucket has them. */
export type EffectiveAccess = AccessSettings & { local_store_days?: number | null };

/** The served ranges the form holds to, when the page has them. */
export interface AccessLimits {
  ttl?: SettingRange;
  retentionDays?: SettingRange;
}

/** The form as typed: `''` in any field means "use the next layer". */
export interface AccessForm {
  mode: string;
  ownerScope: string;
  ttl: string;
  /** `'true'`, `'false'` or `''`. */
  keepOutputs: string;
  retentionDays: string;
  signedLinks: string;
}

/** The form for what is set; a setting left out follows the next layer. */
export function accessFormOf(set: AppAccessSettings['overrides']): AccessForm {
  return {
    mode: set.mode ?? '',
    ownerScope: set.owner_scope ?? '',
    ttl: set.signed_url_ttl_seconds?.toString() ?? '',
    keepOutputs: set.keep_outputs?.toString() ?? '',
    retentionDays: set.retention_days?.toString() ?? '',
    signedLinks: set.signed_links ?? '',
  };
}

/** The request body for the form, or why it can't be sent. */
export function accessBody(form: AccessForm, limits: AccessLimits = {}): { body?: PutAppAccessRequest; error?: string } {
  const body: PutAppAccessRequest = {};
  if (form.mode) body.mode = form.mode as PutAppAccessRequest['mode'];
  if (form.ownerScope) body.owner_scope = form.ownerScope as PutAppAccessRequest['owner_scope'];
  const ttl = wholeIn(form.ttl, 'Link life', limits.ttl, 'a whole number of seconds');
  if (typeof ttl === 'string') return { error: ttl };
  if (ttl !== null) body.signed_url_ttl_seconds = ttl;
  if (form.keepOutputs === 'true' || form.keepOutputs === 'false') body.keep_outputs = form.keepOutputs === 'true';
  const days = wholeIn(form.retentionDays, 'Retention', limits.retentionDays, 'a whole number of days');
  if (typeof days === 'string') return { error: days };
  if (days !== null) body.retention_days = days;
  if (form.signedLinks) body.signed_links = form.signedLinks as PutAppAccessRequest['signed_links'];
  return { body };
}

function duration(seconds: number): string {
  if (seconds % 86_400 === 0) return `${seconds / 86_400} day${seconds === 86_400 ? '' : 's'}`;
  if (seconds % 3600 === 0) return `${seconds / 3600} h`;
  if (seconds % 60 === 0) return `${seconds / 60} min`;
  return `${seconds} s`;
}

const WHO: Record<AccessSettings['owner_scope'], string> = {
  key: 'the key that made the file',
  app: 'any key of the app',
  org: 'any key of the org',
};

/** One line saying whether files are kept, how links work, who may open
 * them, and when kept files are deleted. */
export function describeAccess(s: EffectiveAccess): string {
  const parts: string[] = [];
  if (!s.keep_outputs) parts.push('keeps nothing');
  switch (s.mode) {
    case 'public':
      parts.push(`public links · file route open to ${WHO[s.owner_scope]}`);
      break;
    case 'signed':
      parts.push(`signed links${s.signed_links === 'litegen' ? ' by litegen' : ''} for ${duration(s.signed_url_ttl_seconds)} · open to ${WHO[s.owner_scope]}`);
      break;
    case 'private':
      parts.push(`private: the file route only · open to ${WHO[s.owner_scope]}`);
      break;
    default:
      parts.push(String(s.mode));
  }
  const days = (n: number) => `${n} day${n === 1 ? '' : 's'}`;
  if (s.retention_days > 0) parts.push(`deleted after ${days(s.retention_days)}`);
  else if (s.local_store_days && s.keep_outputs) parts.push(`deleted from this gateway’s disk after ${days(s.local_store_days)}, as nobody has set a time`);
  return parts.join(' · ');
}
