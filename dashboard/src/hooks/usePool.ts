import { useState } from 'react';
import { useConfirm } from '../components/confirm';
import { named, samePool, type ModelPool } from '../components/model-pool';
import { SAVED_MEANWHILE, poolOverNewest } from '../components/over-newest';
import { useAction } from './useAction';
import type { Loaded } from './useLoad';

/**
 * Which models may be used, as it was changed here: ticks are saved together,
 * since one by one "only these three" would pass through "none" on its way. A
 * save reads what is stored first. What somebody else ticked meanwhile is
 * shown, with the ticks made here over it, before anything is sent; where there
 * are no ticks to tell apart, whoever saves is asked whether theirs shall go.
 */
export function usePool(stored: Loaded<ModelPool>, { read, send, done }: {
  read: () => Promise<ModelPool>;
  /** Gives what is stored after it. */
  send: (pool: ModelPool) => Promise<ModelPool>;
  done: string;
}) {
  const [draft, setDraft] = useState<ModelPool | null>(null);
  const saving = useAction();
  const confirm = useConfirm();
  const pool = draft ?? stored.data;

  const save = async (was: ModelPool, picked: ModelPool) => {
    let theirs = was;
    if (!await saving.run(async () => { theirs = await read(); })) return;
    let next = picked;
    if (!samePool(theirs, was)) {
      stored.setData(theirs);
      const both = poolOverNewest(theirs, was, picked);
      if (both && !samePool(both, theirs)) {
        setDraft(both);
        return saving.setError(SAVED_MEANWHILE);
      }
      if (!both && !samePool(picked, theirs) && !await confirm({
        title: 'Replace the models chosen meanwhile?',
        body: `Somebody else allowed ${named(theirs)} since this page read the list. Yours allows ${named(picked)} instead.`,
        action: 'Replace models',
      })) return;
      next = both ?? picked;
    }
    if (await saving.run(async () => stored.setData(await send(next)), { done })) setDraft(null);
  };

  return {
    /** As it is shown: with what was changed here, saved or not. */
    pool,
    changed: draft !== null && stored.data !== undefined && !samePool(draft, stored.data),
    change: setDraft,
    busy: saving.busy,
    error: saving.error,
    save: () => { if (stored.data && pool) void save(stored.data, pool); },
    discard: () => { setDraft(null); saving.setError(''); },
  };
}
