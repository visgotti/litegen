// The form an API key is made and edited with, kept free of React so it is
// unit-tested: what each field sends, and that an edit sends only what it
// changed.
import type { ApiKeyInfo, CreateKeyBody, PatchKeyBody } from '@litegen/sdk';
import { localInstant, toLocalField } from '../dates';
import { numberIn, wholeIn } from '../numbers';
import { PRESETS, presetFor, type ScopePreset } from './key-scopes';

/** The fields as typed: a blank one means no quota, no limit, no expiry, no webhook. */
export interface KeyForm {
  name: string;
  quota: string;
  rpm: string;
  /** Local time, as a `datetime-local` field holds it. */
  expires: string;
  preset: ScopePreset;
  scopes: string;
  webhook: string;
}

export const NEW_KEY: KeyForm = { name: '', quota: '', rpm: '', expires: '', preset: 'ai', scopes: PRESETS.ai.scopes, webhook: '' };

/** The form for a key as it is. */
export function formOfKey(key: ApiKeyInfo): KeyForm {
  return {
    name: key.name,
    quota: key.token_quota == null ? '' : String(key.token_quota),
    rpm: key.rpm_limit == null ? '' : String(key.rpm_limit),
    expires: toLocalField(key.expires_at),
    preset: presetFor(key.scopes),
    scopes: key.scopes,
    webhook: key.webhook_url ?? '',
  };
}

type Fields = Required<Pick<PatchKeyBody, 'name' | 'token_quota' | 'rpm_limit' | 'expires_at' | 'scopes' | 'webhook_url'>>;

/** Every field as the API takes it, or (a string) why it can't be sent. What a value may be is the server's to say. */
function fieldsOf(form: KeyForm): Fields | string {
  const quota = numberIn(form.quota, 'Quota');
  if (typeof quota === 'string') return quota;
  const rpm = wholeIn(form.rpm, 'Requests / minute');
  if (typeof rpm === 'string') return rpm;
  return {
    name: form.name.trim(),
    token_quota: quota,
    rpm_limit: rpm,
    expires_at: localInstant(form.expires) ?? null,
    scopes: form.scopes.trim(),
    webhook_url: form.webhook.trim() || null,
  };
}

/** The body that makes a key, or why it can't be sent. */
export function newKeyBody(form: KeyForm): CreateKeyBody | string {
  const fields = fieldsOf(form);
  if (typeof fields === 'string') return fields;
  // A field left blank is left out: the server's own default applies.
  return Object.fromEntries(Object.entries(fields).filter(([, v]) => v !== null && v !== '')) as unknown as CreateKeyBody;
}

/**
 * The body of an edit: what differs from the key as it was (`shown`), and
 * nothing else, so that changing a limit does not ask again for scopes the
 * key's owner could no longer be given. Null when nothing differs.
 */
export function keyChanges(shown: KeyForm, form: KeyForm): PatchKeyBody | null | string {
  const before = fieldsOf(shown);
  const after = fieldsOf(form);
  if (typeof after === 'string') return after;
  const changed = Object.entries(after).filter(([k, v]) => typeof before === 'string' || before[k as keyof Fields] !== v);
  return changed.length > 0 ? (Object.fromEntries(changed) as PatchKeyBody) : null;
}
