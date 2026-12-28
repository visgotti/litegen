// Making one request and waiting for its result, the same for a single run and
// for each tile of a Compare run. Kept free of React, and handed the API it
// calls, so that it is unit-tested with a fake.
import type { ImageGenerationResponse, Model3dGenerationResponse, ModelInfo, VideoGenerationResponse } from '@litegen/sdk';
import { keptUntil } from '../components/generation-output';
import { errorText, statusOf } from '../errors';
import type { MediaKind, TileResult } from './types';

/** What a request makes. A segmentation answers masks, at an endpoint of its own; a video or a 3D model is a job. */
export type RunKind = MediaKind | 'segment';

export function runKindOf(model: ModelInfo | undefined): RunKind {
  if (model?.media_type === 'model3d' || model?.media_type === 'video') return model.media_type;
  return model?.capabilities.task === 'segment' ? 'segment' : 'image';
}

/** Where each kind of request goes. */
export const ENDPOINT: Record<RunKind, string> = {
  image: '/v1/images/generations', segment: '/v1/images/segmentations', video: '/v1/videos/generations', model3d: '/v1/models3d/generations',
};

/** Why a run was stopped: its person cancelled it. For any other reason, only the waiting stops (see `runOne`). */
export const CANCELLED = 'cancelled';

/** What is said of a run as its person cancels it. An image or a segmentation is made to its end on the server all the same; of a job, what came of
 *  the cancel is said once that is known (`onCancelled`). */
export function cancelledText(kind: RunKind): string {
  if (kind === 'image') return 'Stopped waiting. The image is still being made and billed: it will be listed under Generations.';
  if (kind === 'segment') return 'Stopped waiting. The masks are still being made and billed: the request will be listed under Logs, but LiteGen keeps no masks.';
  return 'Cancelling…';
}

/** What is said of a job that can't be asked about any more: it goes on, and made again it would be billed twice. */
function lostText(kind: 'video' | 'model3d', why: unknown): string {
  const lost = statusOf(why) === undefined ? 'The connection to LiteGen was lost.' : errorText(why).replace(/([^.!?])$/, '$1.');
  return `${lost} The ${kind === 'video' ? 'clip' : '3D model'} is still being made and billed: it will be listed under Generations.`;
}

const POLL_MS = 1500;

export type Answer = Record<string, unknown>;

/** What a run reads of a job, a clip's or a mesh's. */
type Job = Pick<VideoGenerationResponse, 'id' | 'status' | 'progress' | 'error' | 'video_url'> & Pick<Model3dGenerationResponse, 'assets'>;

interface JobRoute {
  generate(body: never, opts: { intervalMs: number }): { submitted: Promise<Job>; droppedParams: Promise<string[]> };
  poll(id: string, opts: { intervalMs: number; signal: AbortSignal }): AsyncIterable<Job>;
}

/** The part of the SDK client a run uses. */
export interface Runner {
  images: { generate(body: never, signal?: AbortSignal): Promise<unknown>; segment(body: never, opts?: { signal?: AbortSignal }): Promise<unknown> };
  videos: JobRoute;
  models3d: JobRoute;
  generations: { cancel(id: string): Promise<unknown> };
}

interface Hooks {
  signal: AbortSignal;
  /** The server took the job, dropping these params (`strict: false` asked it to, instead of refusing). */
  onJob?: (dropped: string[]) => void;
  onProgress?: (percent: number) => void;
  /** What came of the cancel of a job, once the server has said it: it is cancelled, or was too late, and is billed. */
  onCancelled?: (said: string) => void;
}

/**
 * Make one request, and resolve to its finished answer as the server gave it.
 *
 * Cancelled, a job is cancelled on the server too: left alone it would finish,
 * and be billed, while the page calls it cancelled. When the page is left it
 * goes on, and is found under Generations. An image or a segmentation can't be
 * cancelled there: only the waiting stops (`cancelledText`).
 */
export async function runOne(api: Runner, kind: RunKind, body: object, { signal, onJob, onProgress, onCancelled }: Hooks): Promise<Answer> {
  if (kind === 'image') return (await api.images.generate(body as never, signal)) as Answer;
  if (kind === 'segment') return (await api.images.segment(body as never, { signal })) as Answer;

  const route = kind === 'video' ? api.videos : api.models3d;
  // Without the signal: stopping the submit would not take back a job the
  // server may have accepted, and its answer names the one to cancel.
  const submit = route.generate(body as never, { intervalMs: POLL_MS });
  let job = await submit.submitted.catch((why: unknown) => {
    // Refused, there is nothing to cancel. Without an answer nobody knows, and after an error of the server, or of a proxy before it, the job
    // may be made and billed all the same: the error says so.
    if (signal.reason === CANCELLED) {
      const status = statusOf(why);
      onCancelled?.(status === undefined ? lostText(kind, why) : status < 500 ? CANCELLED : errorText(why));
    }
    throw why;
  });
  const { id } = job;
  const stopped = () => {
    if (signal.reason !== CANCELLED) return;
    api.generations.cancel(id).then(
      () => onCancelled?.(CANCELLED),
      // The routine race, a 409: it ended between the last look and the press.
      (why: unknown) => onCancelled?.(statusOf(why) === 409 ? 'It had ended before the cancel arrived: what it made and what it cost are listed under Generations.' : lostText(kind, why)),
    );
  };
  if (signal.aborted) {
    stopped();
    throw new Error(CANCELLED);
  }
  signal.addEventListener('abort', stopped, { once: true });
  try {
    onJob?.(await submit.droppedParams);
    onProgress?.(job.progress);
    for await (const update of route.poll(id, { intervalMs: POLL_MS, signal })) {
      job = update;
      onProgress?.(update.progress);
    }
  } catch (why) {
    if (signal.aborted) throw why;
    throw new Error(lostText(kind, why), { cause: why });
  } finally {
    signal.removeEventListener('abort', stopped);
  }
  if (job.status !== 'completed') throw new Error(job.error || `The job ended ${job.status}.`);
  if (kind === 'video' && !job.video_url) throw new Error('completed without a video');
  if (kind === 'model3d' && !job.assets?.some(a => a.kind === 'mesh')) throw new Error('completed without a mesh asset');
  return { ...job };
}

/** What an answer kept in history holds: the model that made it may be gone. */
export function kindOfAnswer(answer: Answer): RunKind {
  if (Array.isArray(answer.assets)) return 'model3d';
  if (typeof answer.video_url === 'string') return 'video';
  return Array.isArray(answer.masks) ? 'segment' : 'image';
}

/** What a Compare tile shows of a finished answer. */
export function resultOf(kind: MediaKind, answer: Answer): TileResult {
  const { id, usage } = answer as Partial<VideoGenerationResponse>;
  const made = { id, costUsd: usage?.cost_usd, keptUntil: keptUntil(answer) };
  if (kind === 'video') {
    const { video_url, video_url_expires_at } = answer as Partial<VideoGenerationResponse>;
    return { ...made, url: video_url, expires_at: video_url_expires_at };
  }
  if (kind === 'model3d') {
    const { assets } = answer as Partial<Model3dGenerationResponse>;
    return { ...made, assets, url: assets?.find(a => a.kind === 'mesh')?.url };
  }
  const image = (answer as Partial<ImageGenerationResponse>).data?.[0];
  return { ...made, b64_json: image?.b64_json, content_type: image?.content_type, url: image?.url, expires_at: image?.expires_at };
}

/** How many requests of one Compare run are made at once. */
const AT_ONCE = 4;

/** What a tile hears about its request. */
export type Told =
  | { status: 'running' }
  | { status: 'polling'; droppedParams: string[] }
  | { progress: number }
  | { cancelled: string }
  | { status: 'done'; answer: Answer; latencyMs: number }
  | { status: 'error'; why: unknown; latencyMs: number };

/**
 * Make every request, a few at a time, telling `tell` how each goes. Once
 * `signal` has stopped them no more are made, and nothing more is told but what
 * came of each cancel.
 */
export async function runAll<J extends { key: string; mediaType: MediaKind; request: object }>(
  api: Runner, jobs: readonly J[], signal: AbortSignal, tell: (job: J, told: Told) => void,
): Promise<void> {
  const say = (job: J, told: Told) => { if (!signal.aborted) tell(job, told); };
  let next = 0;
  const worker = async () => {
    while (next < jobs.length && !signal.aborted) {
      const job = jobs[next++];
      const started = performance.now();
      const latencyMs = () => Math.round(performance.now() - started);
      say(job, { status: 'running' });
      try {
        const answer = await runOne(api, job.mediaType, job.request, {
          signal,
          onJob: droppedParams => say(job, { status: 'polling', droppedParams }),
          onProgress: progress => say(job, { progress }),
          onCancelled: cancelled => tell(job, { cancelled }),
        });
        say(job, { status: 'done', answer, latencyMs: latencyMs() });
      } catch (why) {
        say(job, { status: 'error', why, latencyMs: latencyMs() });
      }
    }
  };
  await Promise.all(Array.from({ length: Math.min(AT_ONCE, jobs.length) }, worker));
}
