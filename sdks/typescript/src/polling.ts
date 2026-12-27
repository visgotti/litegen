import type { components } from "./generated/schema";
import { LiteGenAPIError, LiteGenConnectionError, LiteGenPollingTimeoutError, LiteGenTimeoutError } from "./errors";
import { pauseAfter, SHORTEST_PAUSE_MS, sleep } from "./waits";

type VideoResponse = components["schemas"]["VideoGenerationResponse"];
type Model3dResponse = components["schemas"]["Model3dGenerationResponse"];

/** Any pollable job response. */
type WithStatus = { status: string };

/** Reads a job's state by its id. */
type GetStatus<T> = (id: string) => Promise<T>;

export interface WaitForCompletionOptions {
  /**
   * Milliseconds between two reads of the job's state. Left out, they are 2 s
   * for the first 20 s, and then a tenth of the time waited so far, at most
   * 10 s: a job of ten minutes is read some 77 times.
   */
  intervalMs?: number;
  /** Total timeout in milliseconds. Default {@link JOB_DEFAULT_TIMEOUT_MS}. */
  timeoutMs?: number;
  /** Optional AbortSignal to cancel polling. */
  signal?: AbortSignal;
}

const TERMINAL_STATUSES = new Set<string>(["completed", "failed", "cancelled"]);

/**
 * What a timeout on this family calls itself. Exported so the client's own 3D
 * polls report the same word as `poll3d`.
 */
export const MODEL3D_KIND = "3D generation";

/**
 * Default polling budget for any job: 2 hours 5 minutes. The server fails a
 * job still running after 2 hours itself, so a poll this long always ends on
 * a terminal status. Giving up sooner does not stop the job: it runs on at the
 * vendor and is billed, and the caller throws away a result it paid for.
 */
export const JOB_DEFAULT_TIMEOUT_MS = 2 * 60 * 60_000 + 5 * 60_000;

/** A 3D job's polling budget: {@link JOB_DEFAULT_TIMEOUT_MS}, as for every job. */
export const MODEL3D_DEFAULT_TIMEOUT_MS = JOB_DEFAULT_TIMEOUT_MS;

/**
 * Consecutive failed status reads a poll rides out before throwing the last
 * one. A status read is a GET, safe to repeat, and over a 30-minute 3D wait a
 * rate-limit 429, a 503 while the proxy sheds load, or a dropped connection is
 * likely; giving up on one throws away a job that keeps running, and billing,
 * on the server.
 */
const MAX_POLL_RETRIES = 5;
const MAX_RETRY_DELAY_MS = 30_000;

/**
 * What `fetch` rejects with when a request got no answer at all, and in Node
 * an answer that breaks off: the errors of a `getStatus` that isn't this
 * client's, which throws its own {@link LiteGenConnectionError}.
 */
const NETWORK_ERROR_MESSAGES = new Set([
  "fetch failed", // Node (undici)
  "terminated", // Node, reading the body
  "Failed to fetch", // Chromium
  "NetworkError when attempting to fetch resource.", // Firefox
  "Load failed", // Safari
  "Network request failed", // React Native
]);

/**
 * Milliseconds to wait before reading the status again after `err`, the
 * `failures`-th failure in a row, or undefined when `err` is final.
 */
function retryDelayMs(err: unknown, failures: number, intervalMs: number): number | undefined {
  if (err instanceof LiteGenAPIError) {
    if (err.status !== 429 && err.status < 500) return undefined;
    if (err.retryAfterMs !== undefined) return err.retryAfterMs;
  } else if (!(err instanceof LiteGenTimeoutError || err instanceof LiteGenConnectionError)) {
    const e = err as { name?: unknown; message?: unknown };
    if (e?.name !== "TypeError" || !NETWORK_ERROR_MESSAGES.has(String(e.message))) return undefined;
  }
  return Math.min(intervalMs * 2 ** (failures - 1), MAX_RETRY_DELAY_MS);
}

/**
 * `opts` with the 3D family's default timeout filled in where none was given.
 * @internal
 */
export function withModel3dDefaults(opts: WaitForCompletionOptions = {}): WaitForCompletionOptions {
  return { ...opts, timeoutMs: opts.timeoutMs ?? MODEL3D_DEFAULT_TIMEOUT_MS };
}

/**
 * Poll any async job, yielding every status update — including the terminal one
 * — as an async iterable. `progress` is LiteGen's unified 0–100 value across
 * every provider and modality, so this loop behaves identically for video and
 * 3D — providers that don't report fine-grained progress simply step toward
 * 100. Iteration stops after the first terminal status (`completed` / `failed`
 * / `cancelled`), which is the final value yielded.
 *
 * A status read that fails transiently (a 429 or 5xx, a timeout, a dropped
 * connection) is retried, after the server's `Retry-After` when it sent one,
 * up to five times in a row; any other error is thrown at once.
 *
 * `getStatus` is called with the id alone and waited for, however long it
 * takes. The client's own polls (`videos.poll`, `generations.waitForCompletion`
 * and so on) also end a status read that hangs once `timeoutMs` is up.
 *
 * `pollVideo` / `poll3d` are thin instantiations of this generator, not
 * separate implementations — a new async media family gets polling for free
 * by wrapping this with its own response type.
 */
export function pollJob<T extends WithStatus>(
  id: string,
  getStatus: GetStatus<T>,
  opts?: WaitForCompletionOptions,
  kind?: string,
): AsyncGenerator<T, T, void> {
  return pollWithin<T>(id, (job) => getStatus(job), opts, kind);
}

/**
 * {@link pollJob} for the client's own status reads: each is told what is left
 * of the poll's timeout, to end by then.
 * @internal
 */
export async function* pollWithin<T extends WithStatus>(
  id: string,
  read: (id: string, leftMs: number) => Promise<T>,
  opts: WaitForCompletionOptions = {},
  kind = "job",
): AsyncGenerator<T, T, void> {
  const timeoutMs = opts.timeoutMs ?? JOB_DEFAULT_TIMEOUT_MS;
  const started = Date.now();
  const deadline = started + timeoutMs;

  let last: T | undefined;
  let failures = 0;
  while (true) {
    if (opts.signal?.aborted) {
      throw new DOMException("Polling aborted", "AbortError");
    }
    const leftMs = deadline - Date.now();
    if (leftMs < 0) {
      throw new LiteGenPollingTimeoutError(id, last?.status, kind);
    }
    try {
      last = await read(id, leftMs);
    } catch (err) {
      const delay = retryDelayMs(err, ++failures, opts.intervalMs ?? SHORTEST_PAUSE_MS);
      if (delay === undefined || failures > MAX_POLL_RETRIES) throw err;
      await sleep(Math.min(delay, Math.max(0, deadline - Date.now())), opts.signal, "Polling aborted");
      continue;
    }
    failures = 0;
    yield last;
    if (TERMINAL_STATUSES.has(last.status)) {
      return last;
    }
    const now = Date.now();
    await sleep(opts.intervalMs ?? pauseAfter(now - started, deadline - now), opts.signal, "Polling aborted");
  }
}

/** Resolve once any job reaches a terminal status, returning the final state. */
export function waitForJob<T extends WithStatus>(
  id: string,
  getStatus: GetStatus<T>,
  opts?: WaitForCompletionOptions,
  kind?: string,
): Promise<T> {
  return lastUpdate(pollJob(id, getStatus, opts, kind));
}

/**
 * The update a poll ends on: the job's final state.
 * @internal
 */
export async function lastUpdate<T>(updates: AsyncGenerator<T, T, void>): Promise<T> {
  let last: T | undefined;
  for await (const update of updates) last = update;
  // A poll always yields at least once before completing.
  return last as T;
}

/**
 * Poll a video job. `for await (const update of client.videos.poll(job.id))`.
 */
export const pollVideo = (
  id: string,
  getStatus: GetStatus<VideoResponse>,
  opts?: WaitForCompletionOptions,
): AsyncGenerator<VideoResponse, VideoResponse, void> =>
  pollJob<VideoResponse>(id, getStatus, opts, "video");

/**
 * Poll a 3D generation job. `for await (const update of client.models3d.poll(job.id))`.
 * Defaults to {@link MODEL3D_DEFAULT_TIMEOUT_MS} when `opts.timeoutMs` is unset.
 */
export const poll3d = (
  id: string,
  getStatus: GetStatus<Model3dResponse>,
  opts?: WaitForCompletionOptions,
): AsyncGenerator<Model3dResponse, Model3dResponse, void> =>
  pollJob<Model3dResponse>(id, getStatus, withModel3dDefaults(opts), MODEL3D_KIND);

/**
 * Resolve once a 3D job reaches a terminal status, returning the final state.
 * Same default timeout as {@link poll3d}.
 */
export const waitForModel3d = (
  id: string,
  getStatus: GetStatus<Model3dResponse>,
  opts?: WaitForCompletionOptions,
): Promise<Model3dResponse> =>
  waitForJob<Model3dResponse>(id, getStatus, withModel3dDefaults(opts), MODEL3D_KIND);

/**
 * Back-compat wrapper. Deliberately concrete rather than a bare alias for
 * `waitForJob`: exporting the generic directly makes TypeScript infer `T` from
 * the caller's `getStatus`, which silently changes inference at existing call
 * sites that relied on the concrete `VideoResponse` signature.
 */
export const waitForCompletion = (
  id: string,
  getStatus: GetStatus<VideoResponse>,
  opts?: WaitForCompletionOptions,
): Promise<VideoResponse> => waitForJob<VideoResponse>(id, getStatus, opts, "video");
