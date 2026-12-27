import { useEffect, useState, type ReactNode } from 'react';
import { Box, Film } from 'lucide-react';
import type { Generation } from '@litegen/sdk';
import { client } from '../sdk-client';
import Picture from './Picture';
import { filesDeleted } from './generation-output';
import { assetsOf, previewOf } from './model3d-assets';

/**
 * The small picture in a list's row: the image, or a 3D result's preview. Never a player or a 3D canvas per row. `small`:
 * the reader may open the files litegen kept for it, so it is asked for one of a few kilobytes, not for all of it.
 */
export default function GenerationThumb({ g, small }: { g: Generation; small?: boolean }) {
  if (filesDeleted(g)) return <span className="mg-muted mg-small" data-testid={`gen-files-deleted-${g.id}`} title={filesDeleted(g)}>files deleted</span>;
  const nothing = <span className="mg-muted">—</span>;
  if (g.status !== 'completed') return nothing;
  if (g.media_type === 'video') return g.result_url ? <Glyph name="video"><Film size={20} aria-hidden /></Glyph> : nothing;
  const model = g.media_type === 'model3d';
  const url = model ? previewOf(assetsOf(g))?.url : g.result_url;
  if (url) return <Small id={g.id} index={small ? placeOf(g, model ? 'preview' : 'image') : -1} url={url} />;
  return model ? <Glyph name="3d"><Box size={20} aria-hidden /></Glyph> : nothing;
}

const Glyph = ({ name, children }: { name: string; children: ReactNode }) => <span className="thumb thumb-glyph" role="img" aria-label={name}>{children}</span>;

/** Which of the files litegen kept for it is the first of `kind`; -1 when it kept none. */
function placeOf(g: Generation, kind: string): number {
  const kept = g.metadata?.assets;
  return Array.isArray(kept) ? kept.findIndex((file: { kind?: unknown } | null) => file?.kind === kind) : -1;
}

/**
 * The file `index` of those litegen kept, made small. It comes through the dashboard's client, since its address wants
 * the sign-in. Without one (-1), and where it can't be had, the whole picture, from wherever it is.
 */
function Small({ id, index, url }: { id: string; index: number; url: string }) {
  const [src, setSrc] = useState<string>();
  const [whole, setWhole] = useState(index < 0);
  useEffect(() => {
    if (index < 0) return;
    const ctrl = new AbortController();
    let made = '';
    client.requestBlob('GET', `/v1/generations/${encodeURIComponent(id)}/assets/${index}?thumbnail=true`, ctrl.signal).then(
      blob => { if (!ctrl.signal.aborted) setSrc(made = URL.createObjectURL(blob)); },
      () => { if (!ctrl.signal.aborted) setWhole(true); },
    );
    return () => {
      ctrl.abort();
      URL.revokeObjectURL(made);
    };
  }, [id, index]);
  const testid = `gen-thumb-${id}`;
  if (whole) return <Picture className="thumb" url={url} testid={testid} alt="" />;
  return <img className="thumb" src={src} alt="" data-testid={testid} />;
}
