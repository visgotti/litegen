import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { compareHistory, dropPlaygroundHistory, dropUnownedHistory, historyOwner, singleHistory, type PlaygroundHistoryEntry } from './playground-history';

// The Playground's last runs, kept in this browser. They hold prompts and
// answers, so one account's are never another's, nor another organization's
//, and a store that is full never fails the run it records.

/** A `localStorage` that holds `limit` characters in all. */
function storage(limit = Infinity) {
  const kept = new Map<string, string>();
  const size = () => [...kept.values()].reduce((n, v) => n + v.length, 0);
  // `Object.keys(localStorage)` lists the stored names, which the proxy mimics.
  return new Proxy({} as Record<string, unknown>, {
    ownKeys: () => [...kept.keys()],
    getOwnPropertyDescriptor: (_, name) => (kept.has(String(name)) ? { enumerable: true, configurable: true, value: kept.get(String(name)) } : undefined),
    get: (_, name) => ({
      getItem: (k: string) => kept.get(k) ?? null,
      setItem: (k: string, v: string) => {
        if (size() - (kept.get(k)?.length ?? 0) + v.length > limit) throw new DOMException('quota exceeded', 'QuotaExceededError');
        kept.set(k, v);
      },
      removeItem: (k: string) => void kept.delete(k),
    } as Record<string, unknown>)[String(name)],
  });
}

const run = (id: string, prompt = 'p'): PlaygroundHistoryEntry => ({
  id, model: 'm', prompt, timestamp: '2026-10-31T00:00:00Z', requestBody: {}, responseBody: {},
});
const ids = (entries: Array<{ id: string }>) => entries.map(e => e.id);

const globals = globalThis as { localStorage?: unknown };
let before: unknown;
beforeEach(() => { before = globals.localStorage; globals.localStorage = storage(); });
afterEach(() => { globals.localStorage = before; });

describe('whose history it is', () => {
  it('is one account’s in one organization', () => {
    const ana = historyOwner('ana', 'acme');
    singleHistory.push(ana, run('1'));
    expect(ids(singleHistory.read(ana))).toEqual(['1']);
    for (const other of [historyOwner('ben', 'acme'), historyOwner('ana', 'globex'), historyOwner(undefined, null)]) {
      expect(singleHistory.read(other), other).toEqual([]);
    }
    expect(compareHistory.read(ana), 'Compare keeps its own').toEqual([]);
  });

  it('is gone after a sign-out, whoever made it, and nothing else is', () => {
    localStorage.setItem('litegen_overview_autorefresh', 'true');
    singleHistory.push(historyOwner('ana', 'acme'), run('1'));
    compareHistory.push(historyOwner('ben', 'acme'), { ...run('2'), kind: 'multi', models: [], results: [] });
    dropPlaygroundHistory();
    expect(Object.keys(localStorage)).toEqual(['litegen_overview_autorefresh']);
  });

  it('kept from before it had an owner is dropped', () => {
    localStorage.setItem('litegen_playground_history', '[{"id":"old"}]');
    localStorage.setItem('litegen_playground_multi_history', '[]');
    dropUnownedHistory();
    expect(Object.keys(localStorage)).toEqual([]);
  });
});

describe('what it keeps', () => {
  const owner = historyOwner('ana', 'acme');

  it('is the last ten runs, less the ones removed', () => {
    for (let i = 1; i <= 12; i++) singleHistory.push(owner, run(String(i)));
    expect(ids(singleHistory.read(owner))).toEqual(['3', '4', '5', '6', '7', '8', '9', '10', '11', '12']);
    singleHistory.remove(owner, '5');
    expect(ids(singleHistory.read(owner))).not.toContain('5');
  });

  it('is what fits: the oldest go first, and a run that fits nowhere fails nothing', () => {
    globals.localStorage = storage(400);
    for (let i = 1; i <= 6; i++) singleHistory.push(owner, run(String(i)));
    const kept = ids(singleHistory.read(owner));
    expect(kept.length).toBeGreaterThan(0);
    expect(kept.at(-1), 'the newest is there').toBe('6');
    expect(() => singleHistory.push(owner, run('huge', 'x'.repeat(1000)))).not.toThrow();
  });

  it('is nothing when the store cannot be read', () => {
    localStorage.setItem('litegen_playground_single:ana:acme', 'not json');
    expect(singleHistory.read(owner)).toEqual([]);
  });
});
