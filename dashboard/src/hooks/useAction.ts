import { useCallback, useRef, useState } from 'react';
import { errorText } from '../errors';
import { showToast } from '../components/toast-store';

export interface Action {
  busy: boolean;
  /** The row the change under way is about (`on`), or ''. */
  busyOn: string;
  /** Why the last change failed, or ''. */
  error: string;
  /**
   * Make a change: `done` is said when it went through, its failure becomes
   * `error`. A press while one runs does nothing, so a double click makes one
   * change. Resolves to whether it went through.
   */
  run: (change: () => Promise<unknown>, said?: { done?: string; on?: string }) => Promise<boolean>;
  setError: (error: string) => void;
}

export function useAction(): Action {
  const [busyOn, setBusyOn] = useState<string | null>(null);
  const [error, setError] = useState('');
  const running = useRef(false);

  const run = useCallback<Action['run']>(async (change, said = {}) => {
    if (running.current) return false;
    running.current = true;
    setBusyOn(said.on ?? '');
    setError('');
    try {
      await change();
      if (said.done) showToast(said.done);
      return true;
    } catch (e) {
      setError(errorText(e));
      return false;
    } finally {
      running.current = false;
      setBusyOn(null);
    }
  }, []);

  return { busy: busyOn !== null, busyOn: busyOn ?? '', error, run, setError };
}
