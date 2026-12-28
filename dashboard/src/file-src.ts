import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { client } from './sdk-client';
import { fileRouteOf, firstLinks } from './file-route';
import { storedFileFetch } from './file-fetch';
import { useFileLinks } from './hooks/useApiAddress';

type Fetched = { url: string; src?: string; mime?: string; refused?: unknown };

/**
 * The links to show files by (`firstLinks`). A list is read again every few
 * seconds while a job runs: the links it had first stay, so that no picture is
 * fetched twice, and no clip or mesh starts over. `renew` takes the newest,
 * for when a first one no longer loads, and says whether they are others.
 */
export function useFirstLinks(newest: readonly string[]): { links: readonly string[]; renew: () => boolean } {
  const [held, setHeld] = useState(newest);
  const links = firstLinks(held, newest);
  if (links !== held) setHeld(links);
  const latest = useRef({ links, newest });
  useEffect(() => { latest.current = { links, newest }; });
  const renew = useCallback(() => {
    const now = latest.current;
    if (now.links.every((link, i) => link === now.newest[i])) return false;
    setHeld(now.newest);
    return true;
  }, []);
  return { links, renew };
}

/**
 * The `src` to give an element showing a stored file: its link, where this page
 * reaches it (`useFileLinks`). But for litegen's file route (`fileRouteOf`):
 * that file is downloaded through the dashboard's own client — its credentials
 * and active tenant — and handed over as a `blob:` URL. `undefined` while it
 * loads, and if it can't be had.
 */
export function useFileSrc(url: string | null | undefined): string | undefined {
  return useFileSource(url).src;
}

/**
 * [`useFileSrc`], with the content type the file route served the file as
 * (`undefined` for any other URL, or while it loads): a file-route URL has no
 * extension to tell a GIF from a video by, and with the error where that route
 * didn't hand it over (`refused`), which `NotShown` says in its place: a key may
 * read of a generation whose files are another's. The first link to a file stays, and
 * `renew` takes a newer one (`useFirstLinks`): an element calls it once its
 * `src` no longer loads.
 */
export function useFileSource(newest: string | null | undefined): { src?: string; mime?: string; refused?: unknown; renew: () => boolean } {
  const { links: [url], renew } = useFirstLinks(newest ? [newest] : []);
  const { here } = useFileLinks();
  const [fetched, setFetched] = useState<Fetched | null>(null);
  useEffect(() => {
    const route = url ? fileRouteOf(url) : null;
    if (!url || !route) return;
    const controller = new AbortController();
    let objectUrl: string | null = null;
    client.generations
      .downloadAsset(route.generationId, route.index, controller.signal)
      .then(blob => {
        objectUrl = URL.createObjectURL(blob);
        setFetched({ url, src: objectUrl, mime: blob.type || undefined });
      })
      .catch(e => {
        if (!controller.signal.aborted) setFetched({ url, refused: e });
      });
    return () => {
      controller.abort();
      if (objectUrl) URL.revokeObjectURL(objectUrl);
    };
  }, [url]);
  if (!url) return { renew };
  if (!fileRouteOf(url)) return { src: here(url), renew };
  return fetched?.url === url ? { src: fetched.src, mime: fetched.mime, refused: fetched.refused, renew } : { renew };
}

/** `fetch` for a stored file, for the 3D viewer, which downloads its model itself: as above, and the same one from render to render. */
export function useStoredFileFetch(): typeof fetch {
  const { here } = useFileLinks();
  return useMemo(() => storedFileFetch((id, index, signal) => client.generations.downloadAsset(id, index, signal), here), [here]);
}
