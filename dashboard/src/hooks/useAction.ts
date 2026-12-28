import { useCallback, useRef, useState } from 'react';
import { errorText, paramOf } from '../errors';
import { showToast } from '../components/toast-store';

export interface Action {
  busy: boolean;
  /** The row the change under way is about (`on`), or ''. */
  busyOn: string;
  /** Why the last change failed, or ''. */
  error: string;
  /** Which field of what was sent that is about, by the API's name for it, or '' where the refusal names none. */
  param: string;
  /**
   * Make a change: `done` is said when it went through, its failure becomes
   * `error`. A press while one runs does nothing, so a double click makes one
   * change. Resolves to whether it went through.
   */
  run: (change: () => Promise<unknown>, said?: { done?: string; on?: string }) => Promise<boolean>;
  setError: (error: string) => void;
}

/**
 * Where a form says why it was refused: `at` the field that the refusal names, by the API's name for it, or `over` the
 * form when it names none that the form has (`fields`).
 */
export function saidWhere({ error, param }: Pick<Action, 'error' | 'param'>, fields: readonly string[]) {
  const atField = fields.includes(param);
  return { at: (field: string) => (atField && field === param ? error : ''), over: atField ? '' : error };
}

export function useAction(): Action {
  const [busyOn, setBusyOn] = useState<string | null>(null);
  const [{ error, param }, setFailure] = useState({ error: '', param: '' });
  const running = useRef(false);
  const setError = useCallback((why: string) => setFailure({ error: why, param: '' }), []);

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
      setFailure({ error: errorText(e), param: paramOf(e) });
      return false;
    } finally {
      running.current = false;
      setBusyOn(null);
    }
  }, [setError]);

  return { busy: busyOn !== null, busyOn: busyOn ?? '', error, param, run, setError };
}
