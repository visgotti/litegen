/** One run made in the Playground's Single mode. */
export interface PlaygroundHistoryEntry {
  id: string;
  model: string;
  prompt: string;
  timestamp: string;
  requestBody: Record<string, unknown>;
  responseBody: Record<string, unknown>;
  /** How long the answer took, in milliseconds. */
  tookMs?: number;
  /** The names of the files the request used, by upload id. */
  files?: Record<string, string>;
  /** How many images `requestBody` carried itself, which history does not
   *  keep: running it again must ask for them, not run without. */
  strippedRefs?: number;
}

export interface MultiRunResult {
  model: string;
  request: Record<string, unknown>;
  response?: Record<string, unknown>;
  error?: string;
}

/** One Compare run: a prompt over several models. */
export interface MultiRunHistoryEntry {
  id: string;
  kind: 'multi';
  prompt: string;
  timestamp: string;
  models: string[];
  results: MultiRunResult[];
}

// The last ten runs of each kind, kept in this browser. They hold prompts and
// answers, so they belong to one sign-in in one organization (`owner`), and
// signing out drops every one.
const PREFIX = 'litegen_playground_';
const CAP = 10;

/** One kind of history, by owner. */
function historyOf<T extends { id: string }>(kind: string) {
  const at = (owner: string) => `${PREFIX}${kind}:${owner}`;
  const read = (owner: string): T[] => {
    try {
      return JSON.parse(localStorage.getItem(at(owner)) ?? '[]') as T[];
    } catch {
      return [];
    }
  };
  /** Write `entries`, dropping the oldest until they fit. A full or missing
   *  store never fails the run being recorded: it was made, and billed. */
  const write = (owner: string, entries: T[]) => {
    for (let from = 0; from <= entries.length; from++) {
      try {
        localStorage.setItem(at(owner), JSON.stringify(entries.slice(from)));
        return;
      } catch {
        // Too large for what is left: try without the oldest entry.
      }
    }
  };
  return {
    read,
    push: (owner: string, entry: T) => write(owner, [...read(owner), entry].slice(-CAP)),
    remove: (owner: string, id: string) => write(owner, read(owner).filter(e => e.id !== id)),
  };
}

export const singleHistory = historyOf<PlaygroundHistoryEntry>('single');
export const compareHistory = historyOf<MultiRunHistoryEntry>('compare');

/** Whose history the Playground shows: this person, or the API key, in this organization. */
export function historyOwner(userId: string | undefined, org: string | null): string {
  return `${userId ?? 'key'}:${org ?? ''}`;
}

/** Forget every run this browser kept, whoever made it. */
export function dropPlaygroundHistory(): void {
  for (const name of Object.keys(localStorage)) if (name.startsWith(PREFIX)) localStorage.removeItem(name);
}

/** The runs kept before they had an owner could be anyone's. */
export function dropUnownedHistory(): void {
  localStorage.removeItem('litegen_playground_history');
  localStorage.removeItem('litegen_playground_multi_history');
}
