// What the lists of requests say of one, kept free of React so it is unit-tested.
import type { ApiKeyInfo } from '@litegen/sdk';
import type { RequestRow } from '../reads';

/** The beginning of an id, enough to tell it from the others on a page. */
export const shortId = (id: string) => `${id.slice(0, 8)}…`;

/** Who made a request, in a few words. There is no name for what is gone, or what is not the reader's to know. */
export function madeBy({ key_id, key_name, user_id, user_email }: Pick<RequestRow, 'key_id' | 'key_name' | 'user_id' | 'user_email'>): string {
  if (key_id) return key_name ?? `key ${shortId(key_id)}`;
  if (user_id) return user_email ?? `person ${shortId(user_id)}`;
  return 'master key';
}

export const mediaName = (mediaType: string) => (mediaType === 'model3d' ? '3D' : mediaType);

/** What a request can become. A job is `pending` until it ends. */
export const STATUSES = ['completed', 'failed', 'pending', 'cancelled'];
export const MEDIA = ['image', 'video', 'model3d'].map(value => ({ value, label: mediaName(value) }));

/** The keys to choose one from: by name, with the id beside it where two have the same, and the revoked ones last. */
export function keyChoices(keys: readonly ApiKeyInfo[]): { value: string; label: string }[] {
  const gone = (k: ApiKeyInfo) => Number(k.status === 'revoked');
  const alike = (k: ApiKeyInfo) => keys.filter(other => other.name === k.name).length > 1;
  return [...keys].sort((a, b) => gone(a) - gone(b) || a.name.localeCompare(b.name))
    .map(k => ({ value: k.id, label: [k.name, alike(k) && `(${k.public_id ?? k.prefix})`, gone(k) && '(revoked)'].filter(Boolean).join(' ') }));
}
