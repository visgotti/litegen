// Where a picture or a clip is, and what it is called when it is saved. Kept
// free of React so that it is unit-tested.
import type { Generation } from '@litegen/sdk';
import type { fileRouteOf } from '../file-route';
import { extensionOf } from './model3d-assets';

/** A file by the generation it is of and its place among its files: litegen serves it there wherever it is kept. */
export type FilePlace = NonNullable<ReturnType<typeof fileRouteOf>>;

/** Where a picture or a clip is: its file's address, or, where none was kept, the picture itself. */
export interface ResultFile {
  url?: string | null;
  b64?: string | null;
  /** What `b64` holds. */
  mime?: string | null;
  /** When `url` stops working, if it is a signed link. */
  until?: string | null;
  /** What to call it when it is saved (`fileNameOf`). */
  name: string;
  place?: FilePlace;
}

/** The picture or the clip a generation keeps; null when it has none. */
export function storedFile({ id, model, result_url: url, metadata }: Generation): (ResultFile & { url: string }) | null {
  if (!url) return null;
  const assets = (metadata as { assets?: unknown } | null | undefined)?.assets;
  const asset = (Array.isArray(assets) ? (assets as Array<{ url?: unknown; expires_at?: string } | null>) : []).find(a => a?.url === url);
  return { url, until: asset?.expires_at, name: fileNameOf({ model, id, url }), place: { generationId: id, index: 0 } };
}

/**
 * `flux-2-pro-8871c801.webp`: the model, the start of the generation's id, and
 * the ending the file's address has. `index` numbers the pictures of an answer
 * that holds several, from the second on.
 */
export function fileNameOf({ model, id, url, index = 0 }: { model: string; id?: string; url?: string | null; index?: number }): string {
  const made = id?.match(/[0-9a-f]{8}(?=-)/)?.[0] ?? id;
  const name = [model.slice(model.lastIndexOf('/') + 1) || 'result', made, index > 0 ? index + 1 : undefined].filter(Boolean).join('-').replace(/[^\w.-]+/g, '-');
  const extension = url ? extensionOf(url) : '';
  return extension ? `${name}.${extension}` : name;
}

const ENDINGS: Record<string, string> = {
  'image/png': 'png', 'image/jpeg': 'jpg', 'image/webp': 'webp', 'image/gif': 'gif', 'image/avif': 'avif', 'image/svg+xml': 'svg',
  'video/mp4': 'mp4', 'video/webm': 'webm', 'video/quicktime': 'mov',
};

/** `name`, with the ending of the file's type where it has none of its own: a private file's address doesn't say what it is. */
export function withExtension(name: string, type: string): string {
  const ending = ENDINGS[type.split(';', 1)[0]];
  const has = Object.values(ENDINGS).some(e => name.endsWith(`.${e}`)) || /\.[a-z0-9]{2,5}$/.test(name);
  return has || !ending ? name : `${name}.${ending}`;
}
