let made = 0;

/** An id for a list this browser keeps. Not `crypto.randomUUID`: over plain http, as a gateway in a private network may be reached, a browser has none. */
export function newId(): string {
  made += 1;
  return `${Date.now().toString(36)}-${made.toString(36)}`;
}
