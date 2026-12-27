import { useCallback, useEffect, useRef, useState } from 'react';
import { errorText } from '../errors';
import { afterWaiting } from './again';
import { NO_ANSWERS, answered, failed, shown, type Answers, type Shown } from './load-state';

export interface Loaded<T> extends Shown<T> {
  /** Read again: a Retry, or after a change. */
  reload: () => void;
  /** Take a change's own answer as the newest data. */
  setData: (data: T) => void;
}

/**
 * Reads what a page shows. `key` names the question (its filters, its page):
 * a new key asks again, `null` asks nothing. Only the newest question's answer
 * counts, so a slow one never lands on top of a later one. What is shown while
 * it loads, and after it fails, is `load-state.ts`'s to say.
 *
 * `again` asks for another read, so many milliseconds after each answer; the
 * next one never starts while one is under way, or while nobody sees the page.
 */
export function useLoad<T>(
  key: string | null,
  read: (signal: AbortSignal) => Promise<T>,
  again?: (data: T | undefined) => number | undefined,
): Loaded<T> {
  const [held, setHeld] = useState<Answers<T>>(NO_ANSWERS);
  const [reads, setReads] = useState(0);
  const latest = useRef(read);
  useEffect(() => { latest.current = read; });
  const underWay = useRef<AbortController | null>(null);

  useEffect(() => {
    if (key === null) return;
    const ctrl = new AbortController();
    underWay.current = ctrl;
    latest.current(ctrl.signal).then(
      data => { if (!ctrl.signal.aborted) setHeld(answered(key, data)); },
      e => { if (!ctrl.signal.aborted) setHeld(h => failed(h, key, errorText(e))); },
    );
    return () => ctrl.abort();
  }, [key, reads]);

  const wait = key !== null && held.asked === key ? again?.(held.data) : undefined;
  useEffect(() => {
    if (wait === undefined) return;
    return afterWaiting(wait, () => setReads(n => n + 1));
  }, [wait, held]);

  const reload = useCallback(() => setReads(n => n + 1), []);
  const setData = useCallback((data: T) => {
    if (key === null) return;
    underWay.current?.abort();
    setHeld(answered(key, data));
  }, [key]);

  return { ...shown(held, key), reload, setData };
}
