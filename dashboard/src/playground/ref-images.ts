/**
 * Pure helpers behind the reference-image picker, kept out of the component so
 * they are unit-testable without a DOM and so the component module exports
 * only components (react-refresh requires that for hot reload).
 */
import type { RefEntry } from './types';

/** What a request carries besides its image, well within a megabyte. */
const REQUEST_ENVELOPE_BYTES = 1024 * 1024;

/**
 * How large an image may go inside a request, for the endpoint that takes no
 * other (a segmentation). The server says how large a request it takes
 * (`capabilities.max_request_bytes` on `GET /v1/models`, N2), and an image in
 * it is base64, 4/3 its size.
 */
export function inlineBudget(maxRequestBytes: number): number {
  return Math.max(0, Math.floor(((maxRequestBytes - REQUEST_ENVELOPE_BYTES) * 3) / 4));
}

/** Whether `s` is a URL the server can fetch: absolute http(s) only. */
export function isFetchableUrl(s: string): boolean {
  try {
    const u = new URL(s);
    return u.protocol === 'http:' || u.protocol === 'https:';
  } catch {
    return false;
  }
}

/** `10.0 MB` — for limits and file sizes in the picker's messages. */
export function formatMiB(bytes: number): string {
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

/**
 * The references in a role the selected models take. A model switch can leave
 * others behind; they are never sent (`refsForModel`), so they mustn't count
 * toward the new model's caps either, or they'd block its uploads unseen.
 */
export function refsOfRoles(refs: RefEntry[], roles: ReadonlyArray<{ role: string }>): RefEntry[] {
  return refs.filter(x => roles.some(r => r.role === x.role));
}

/** A file as a `data:` URL — the form the API accepts for `type: "base64"`
 *  (it strips the prefix itself, and uses its mime type when the provider
 *  needs one). */
export function readAsDataUrl(file: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => (typeof reader.result === 'string' ? resolve(reader.result) : reject(new Error('unreadable')));
    reader.onerror = () => reject(reader.error ?? new Error('unreadable'));
    reader.readAsDataURL(file);
  });
}

/**
 * A request as history keeps it: without the image a segmentation carries
 * inside it. This browser has some 5 MB for everything it keeps. Every other
 * request names its images, and is kept as it was sent.
 */
export function withoutInlineImage(body: Record<string, unknown>): Record<string, unknown> {
  if (typeof body.image !== 'string') return body;
  const rest = { ...body };
  delete rest.image;
  return rest;
}

/** A segmentation answer without its mask PNGs, which are as large as the
 *  image: what history keeps (the boxes and scores). */
export function withoutInlineMasks(response: Record<string, unknown>): Record<string, unknown> {
  const masks = response.masks;
  if (!Array.isArray(masks)) return response;
  return {
    ...response,
    masks: masks.map(m => {
      if (!m || typeof m !== 'object') return m;
      const kept = { ...(m as Record<string, unknown>) };
      delete kept.png_base64;
      return kept;
    }),
  };
}
