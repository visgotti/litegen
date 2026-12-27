import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { ModelSchema } from '@litegen/sdk';
import { errorText } from '../errors';
import { client } from '../sdk-client';

export interface ModelSchemas {
  /** By model id, each as soon as it has been read. */
  schemasById: Record<string, ModelSchema>;
  /** The models whose schema could not be read, and why the first of them couldn't. */
  unread: string[];
  unreadWhy: string;
  retry: () => void;
}

/** What each of these models takes. A schema is read once while the page is open. */
export function useModelSchemas(ids: string[]): ModelSchemas {
  const [read, setRead] = useState<Record<string, ModelSchema>>({});
  const [failed, setFailed] = useState<Record<string, string>>({});
  const asked = useRef(new Set<string>());

  const ask = useCallback((id: string) => {
    if (asked.current.has(id)) return;
    asked.current.add(id);
    client.models.getSchema(id).then(
      schema => setRead(now => ({ ...now, [id]: schema })),
      e => {
        asked.current.delete(id);
        setFailed(now => ({ ...now, [id]: errorText(e) }));
      },
    );
  }, []);

  const key = ids.join(',');
  useEffect(() => { if (key) key.split(',').forEach(ask); }, [key, ask]);

  const schemasById = useMemo(
    () => Object.fromEntries(key.split(',').filter(id => id in read).map(id => [id, read[id]])),
    [key, read],
  );
  const unread = ids.filter(id => id in failed && !(id in read));
  const retry = () => {
    setFailed({});
    unread.forEach(ask);
  };
  return { schemasById, unread, unreadWhy: unread.length ? failed[unread[0]] : '', retry };
}
