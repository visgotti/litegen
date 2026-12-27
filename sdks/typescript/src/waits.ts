/** How long the client waits before it asks again, and when it does. */
import { LiteGenAPIError, LiteGenConnectionError, LiteGenTimeoutError } from "./errors";

/** Wait `ms`, or reject with an `AbortError` when `signal` aborts first. @internal */
export function sleep(ms: number, signal?: AbortSignal, aborted = "Request aborted"): Promise<void> {
  return new Promise((resolve, reject) => {
    const abort = () => {
      clearTimeout(t);
      reject(new DOMException(aborted, "AbortError"));
    };
    if (signal?.aborted) return reject(new DOMException(aborted, "AbortError"));
    const t = setTimeout(() => {
      signal?.removeEventListener("abort", abort);
      resolve();
    }, ms);
    signal?.addEventListener("abort", abort, { once: true });
  });
}

// ─── Something that takes its time ───────────────────────────────────────────

/** The pause between two reads of a job that has just begun. */
export const SHORTEST_PAUSE_MS = 2_000;
const LONGEST_PAUSE_MS = 10_000;

/**
 * How long to pause between two reads of something that has been waited for
 * `waitedMs`: ever longer, since what has taken minutes may take minutes more,
 * and each read counts against the key's rate limit. A wait that ends in
 * `leftMs` has its last read shortly before then, not after.
 * @internal
 */
export function pauseAfter(waitedMs: number, leftMs = Infinity): number {
  const pause = Math.min(LONGEST_PAUSE_MS, Math.max(SHORTEST_PAUSE_MS, waitedMs / 10));
  return Math.min(pause, Math.max(SHORTEST_PAUSE_MS, leftMs - SHORTEST_PAUSE_MS));
}

// ─── A request that failed ───────────────────────────────────────────────────

/** How often a read is sent again when `maxRetries` doesn't say. */
export const READ_RETRIES = 2;

const FIRST_RETRY_MS = 500;
const LONGEST_RETRY_MS = 8_000;

/** The longest `Retry-After` waited out. A server that asks for more is heard by the caller, who may have better to do. */
const LONGEST_ASKED_MS = 60_000;

/** What says that the server, or a proxy before it, can't answer now but may in a moment. */
const PASSING = new Set([429, 502, 503, 504]);

/** Whether the server says that the request under this Idempotency-Key is still running. */
function isStillRunning(err: unknown): err is LiteGenAPIError {
  return err instanceof LiteGenAPIError && err.status === 409 && err.code === "idempotency_request_in_progress";
}

/** Whether the same request may work when it is sent again: by what the server says of it, else by the status. */
function mayPass(err: LiteGenAPIError): boolean {
  // A failure on record under its Idempotency-Key is the answer to that key from now on.
  if (err.headers?.get("idempotent-replayed") === "true") return false;
  const said = err.headers?.get("x-should-retry");
  if (said === "true" || said === "false") return said === "true";
  return err.retryable ?? (PASSING.has(err.status) || isStillRunning(err));
}

/**
 * How long to wait, in ms, before a request is sent again that has failed
 * `failures` times in a row, `err` being the last; undefined when it shouldn't
 * be: the failure is final, or its wait is the caller's to decide on.
 *
 * One that took longer than its caller allows is sent again only when it is
 * `billed`, under its Idempotency-Key: the server goes on making it, and has
 * the answer for whoever asks.
 * @internal
 */
export function pauseBeforeRetry(err: unknown, failures: number, billed: boolean): number | undefined {
  if (err instanceof LiteGenAPIError) {
    if (!mayPass(err)) return undefined;
    if (err.retryAfterMs !== undefined) return err.retryAfterMs <= LONGEST_ASKED_MS ? err.retryAfterMs : undefined;
  } else if (!(err instanceof LiteGenConnectionError || (billed && err instanceof LiteGenTimeoutError))) {
    return undefined;
  }
  // Up to a quarter less, so that clients cut off together don't all come back at once.
  return Math.min(FIRST_RETRY_MS * 2 ** (failures - 1), LONGEST_RETRY_MS) * (1 - Math.random() / 4);
}

/**
 * How long to wait, in ms, before asking for the answer of a request again
 * that the server says is still running: an earlier try brought it, and
 * whoever asks under its key is answered once it is made. Undefined for any
 * other failure, and once this try has had its `timeoutMs`.
 * @internal
 */
export function pauseWhileRunning(err: unknown, triedForMs: number, timeoutMs: number): number | undefined {
  if (!isStillRunning(err) || triedForMs >= timeoutMs) return undefined;
  return Math.max(err.retryAfterMs ?? 0, Math.min(pauseAfter(triedForMs), timeoutMs - triedForMs));
}

/**
 * An `Idempotency-Key` nobody has used. `randomUUID` isn't there on a page
 * served over plain HTTP, nor in Node 18.
 * @internal
 */
export function newIdempotencyKey(): string {
  const unique = globalThis.crypto?.randomUUID?.() ?? [Date.now(), Math.random(), Math.random()].map((n) => n.toString(36).replace(".", "")).join("-");
  return `litegen-sdk-${unique}`;
}
