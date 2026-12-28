import { createContext, useContext, useEffect, useMemo, useRef } from 'react';
import type { Upload } from '@litegen/sdk';
import { client } from '../sdk-client';

export interface Uploads {
  /** Send `file` to litegen, once, for the requests that will name it. Resolves to undefined when `stop(id)` came first; its refusal is thrown. */
  send: (id: string, file: File) => Promise<Upload | undefined>;
  stop: (id: string) => void;
}

/** Of a form that outlives its fields, a comparison's: its files go on being sent. */
export const FormsUploads = createContext<Uploads | null>(null);

/** Files of this computer as inputs (`POST /v1/uploads`). Those still on their way are stopped when their field goes, or the form that holds them. */
export function useUploads(): Uploads {
  const own = useOwnUploads();
  return useContext(FormsUploads) ?? own;
}

export function useOwnUploads(): Uploads {
  const live = useRef(new Map<string, AbortController>());
  useEffect(() => {
    const sending = live.current;
    return () => { for (const ctrl of sending.values()) ctrl.abort(); };
  }, []);
  return useMemo(() => ({
    async send(id, file) {
      const ctrl = new AbortController();
      live.current.set(id, ctrl);
      try {
        const upload = await client.uploads.send(file, ctrl.signal);
        return ctrl.signal.aborted ? undefined : upload;
      } catch (e) {
        if (ctrl.signal.aborted) return undefined;
        throw e;
      } finally {
        live.current.delete(id);
      }
    },
    stop: id => live.current.get(id)?.abort(),
  }), []);
}
