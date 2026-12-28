// What a person is told when a call fails. Fields are duck-typed, as
// `LiteGenAPIError` carries them: the dashboard reaches the SDK through a
// link, where `instanceof` can meet a second copy of the class.

type Failure = { status?: unknown; code?: unknown; param?: unknown; retryAfterMs?: unknown };
const failure = (e: unknown): Failure => (typeof e === 'object' && e !== null ? e : {});

/** The HTTP status of a refusal; undefined for a call that got no answer. */
export function statusOf(e: unknown): number | undefined {
  const { status } = failure(e);
  return typeof status === 'number' ? status : undefined;
}

/** The refusal's machine-readable reason, e.g. `email_taken`. */
export function codeOf(e: unknown): string | undefined {
  const { code } = failure(e);
  return typeof code === 'string' ? code : undefined;
}

/** The field of the request that a refusal is about, by the API's name for it; '' where it names none. */
export function paramOf(e: unknown): string {
  const { param } = failure(e);
  return typeof param === 'string' ? param : '';
}

/** How long the server asked to wait (`Retry-After` on a 429 or 503), in ms. */
export function retryWaitMs(e: unknown): number | undefined {
  const { status, retryAfterMs } = failure(e);
  if (status !== 503 && status !== 429) return undefined;
  return typeof retryAfterMs === 'number' && retryAfterMs > 0 ? retryAfterMs : undefined;
}

/** `40 seconds`, `about 14 minutes`. */
export function waitText(ms: number): string {
  const seconds = Math.ceil(ms / 1000);
  if (seconds <= 90) return `${seconds} second${seconds === 1 ? '' : 's'}`;
  return `about ${Math.ceil(seconds / 60)} minutes`;
}

const NO_ANSWER = /failed to fetch|networkerror|load failed/i;

/** How the SDK ends what it says of a call that costs something and got no whole answer. It tells which one that is, and says it to a program. */
const MADE_ALL_THE_SAME = /(?:If the request arrived, it|It) may still be made there, and billed: its row is in `logs\.list\(\)`\.$/;
/** The same to a person, before they ask for it once more. */
const LOOK_FIRST = 'What you asked for may be made, and billed, all the same: look under Generations or Logs before you try again.';

/** The server's own words, with the wait it asked for; or that it did not answer. */
export function errorText(e: unknown): string {
  const status = statusOf(e);
  const message = e instanceof Error ? e.message : String(e);
  if (status === undefined) {
    if (MADE_ALL_THE_SAME.test(message)) return `No answer from LiteGen. ${LOOK_FIRST}`;
    return NO_ANSWER.test(message) ? 'Can’t reach LiteGen. Check your connection and try again.' : message;
  }
  // A proxy before the server may have given up first.
  const said = message.replace(MADE_ALL_THE_SAME, LOOK_FIRST) || `LiteGen answered ${status}.`;
  const wait = retryWaitMs(e);
  // Some refusals already say the wait themselves.
  if (wait === undefined || /(after|again in) (about )?\d/i.test(said)) return said;
  const why = said.replace(/\s*try again later\.?$/i, '');
  return `${/[.!?]$/.test(why) ? why : `${why}.`} Try again in ${waitText(wait)}.`;
}
