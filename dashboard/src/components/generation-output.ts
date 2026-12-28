/**
 * Pure decisions behind showing a request's result (the trace panel, the
 * Generations page). Kept out of the component files so they are
 * unit-testable without a DOM and so the component modules export only
 * components (react-refresh requires that for hot reload).
 */
import type { Generation, RequestArtifact } from '@litegen/sdk';
import { whenText } from '../dates';
import { extensionOf, isBrowserImage } from './model3d-assets';

/** How often a list or a panel asks again while a generation in it still runs. */
export const POLL_INTERVAL_MS = 3000;

const RUNNING = new Set(['pending', 'processing']);

/** Whether the generation may still change by itself. A status added later is not known to, so it is not asked about for ever. */
export function isRunning(status: string): boolean {
  return RUNNING.has(status);
}

/** What was asked for, in the words of the request, as far as the row has them: a mesh made from pictures has none. */
export function promptOf(g: Pick<Generation, 'metadata'>): string {
  const request = g.metadata?.request as { prompt?: unknown } | null | undefined;
  return typeof request?.prompt === 'string' ? request.prompt : '';
}

/** Until when LiteGen keeps the files of `made`, a generation or the answer that brought it; undefined where they stay until somebody deletes them, and where it kept none. */
export const keptUntil = (made: { files_kept_until?: string | null }): string | undefined => made.files_kept_until ?? undefined;

/** That some of a deleted generation's files could not be, and whose they are to delete; '' when all went. */
export function filesLeft(g: Generation): string {
  const n = g.files_left ?? 0;
  if (n === 0) return '';
  const [files, they, are] = n === 1 ? ['1 file', 'it', 'is'] : [`${n} files`, 'they', 'are'];
  return `${files} could not be deleted: ${they} ${are} in a place LiteGen no longer uses, such as the application’s former bucket, and ${are} yours to delete.`;
}

/** That a generation's files are gone, when, why, and which are not; '' while they are kept. */
export function filesDeleted(g: Generation): string {
  if (!g.files_deleted_at) return '';
  const why = {
    retention: ', once the application had kept them as long as it does',
    local_store: ': nobody had set how long to keep them, and this gateway’s own disk does for so many days',
  }[g.files_deleted_reason ?? ''] ?? '';
  return [`Its files were deleted on ${whenText(g.files_deleted_at)}${why}.`, filesLeft(g)].filter(Boolean).join(' ');
}

/** The answer to a deletion somebody asked for: throws what to say when some of the files are still there. */
export function checkAllDeleted(answer: Generation): void {
  const left = filesLeft(answer);
  if (left) throw new Error(left);
}

/**
 * Whether the Visual tab should render this artifact from its generation row
 * instead of from the artifact itself. An async (video, 3D) artifact is
 * written at submit time, before the result exists, and is never updated: the
 * generation row, whose id is the artifact's `request_id`, has the result.
 *
 * - video: only while the artifact has no URL. A provider that answers
 *   synchronously already put the final URL on the artifact.
 * - model3d: always. Its output is an asset list (mesh + textures + preview)
 *   that exists only in the generation's `metadata.assets`; no path writes a
 *   3D artifact's `output_value`, and a single URL could not carry the list.
 */
export function resolvesViaGeneration(artifact: RequestArtifact): boolean {
  if (artifact.output_kind !== 'url') return false;
  if (artifact.media_type === 'model3d') return true;
  return artifact.media_type === 'video' && !artifact.output_value;
}

/**
 * What the Visual tab says for an artifact that holds no output of its own,
 * or `null` when the tab shows one. The server keeps no copy for either:
 *
 * - `generation`: a cache hit, whose answer was an earlier generation's;
 *   `output_value` is that generation's id, and the generation holds the image.
 * - `deleted`: the output's files were deleted (retention), and the request
 *   log's copy with them; the prompt and params stay.
 */
export function artifactNote(artifact: RequestArtifact): { testId: string; text: string } | null {
  if (artifact.output_kind === 'generation') {
    return { testId: 'trace-visual-from-cache', text: `Served from the cache: generation ${artifact.output_value}` };
  }
  if (artifact.output_kind === 'deleted') {
    return {
      testId: 'trace-visual-deleted',
      text: 'Deleted: the files of this output were deleted, so LiteGen keeps no copy of it. The prompt and params stay.',
    };
  }
  return null;
}

/**
 * The generation the trace panel's "Delete files" deletes, and what it asks
 * first. A request's own generation has its id. A cache hit has none of its
 * own: its answer was an earlier generation's (`output_value`), so it deletes
 * that one, and the server removes the log entries of every request served
 * from it.
 */
export function deleteTarget(logId: string, artifact: RequestArtifact | null): { generationId: string; confirm: string } {
  if (artifact?.output_kind === 'generation' && artifact.output_value) {
    const id = artifact.output_value;
    return {
      generationId: id,
      confirm: `This request was served from the cache, from generation ${id}. That generation’s files and prompt are deleted, `
        + 'and the log entries of every request served from it. Billing records stay.',
    };
  }
  return { generationId: logId, confirm: "This generation’s files and its prompt are deleted for good. Its billing record stays." };
}

/**
 * Whether a video generation's result is actually an image (an animated GIF,
 * e.g. mock/visual-video-gen), which must go in an `<img>` to animate — the
 * same special case `VisualTab` makes from `output_mime`. A generation row
 * carries no mime, so the URL is checked too: a `data:image/` URL, or an
 * image file extension.
 */
export function videoResultIsImage(url: string | null | undefined, mime?: string | null): boolean {
  if (mime) return mime.startsWith('image/');
  if (!url) return false;
  if (url.startsWith('data:')) return url.startsWith('data:image/');
  return isBrowserImage(extensionOf(url));
}
