import { useEffect, useRef, useState } from 'react';
import { errorText } from '../errors';
import { client } from '../sdk-client';
import { CANCELLED, cancelledText, resultOf, runAll, type Told } from './run';
import type { CompareJob, ResultTileState } from './types';

/** What a tile shows of what it was told. */
function patchOf(job: CompareJob, told: Told): Partial<ResultTileState> {
  if ('progress' in told) return told;
  if ('cancelled' in told) return { status: 'error', error: told.cancelled };
  if (told.status === 'error') return { status: 'error', error: errorText(told.why), latencyMs: told.latencyMs };
  if (told.status !== 'done') return told;
  const { answer, ...done } = told;
  return { ...done, ...resultOf(job.mediaType, answer) };
}

/** The tiles of a Compare run, and the run that fills them. Leaving it stops the waiting, not the jobs: they are found under Generations. */
export function useFanOut() {
  const [tiles, setTiles] = useState<ResultTileState[]>([]);
  const [running, setRunning] = useState(false);
  const current = useRef<AbortController | null>(null);

  useEffect(() => () => current.current?.abort(), []);

  /** Make every job, a tile each. With `only`, the jobs are one model's, made again among the other tiles. */
  const run = async (jobs: CompareJob[], only?: string): Promise<void> => {
    if (current.current) return;
    const ctrl = new AbortController();
    current.current = ctrl;
    setRunning(true);
    const fresh: ResultTileState[] = jobs.map(({ key, modelId, index, mediaType, request }) => ({ key, modelId, index, mediaType, request, status: 'queued' }));
    setTiles(now => (only ? now.flatMap(t => (t.modelId !== only ? [t] : t.index === 0 ? fresh : [])) : fresh));
    await runAll(client, jobs, ctrl.signal, (job, told) => {
      // By its request too: what came of a cancel may come once a newer run has a tile in that place.
      setTiles(now => now.map(t => (t.key === job.key && t.request === job.request ? { ...t, ...patchOf(job, told) } : t)));
    });
    // Cancelled: the page has moved on already, perhaps to another run.
    if (current.current !== ctrl) return;
    current.current = null;
    setRunning(false);
  };

  const cancel = () => {
    current.current?.abort(CANCELLED);
    current.current = null;
    setRunning(false);
    // One still queued was never asked for.
    const error = (t: ResultTileState) => (t.status === 'queued' ? CANCELLED : cancelledText(t.mediaType));
    setTiles(now => now.map(t => (t.status === 'done' || t.status === 'error' ? t : { ...t, status: 'error', error: error(t) })));
  };

  return { tiles, running, run, cancel };
}
