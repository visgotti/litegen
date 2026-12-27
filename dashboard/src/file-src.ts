import { useCallback, useEffect, useRef, useState } from 'react';
import { client } from './sdk-client';
import { fileRouteOf, firstLinks } from './file-route';
import { storedFileFetch } from './file-fetch';

type Fetched = { url: string; src: string; mime?: string };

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
 * The `src` to give an element showing a stored file. Every URL is used as it
 * is, except litegen's file route (`fileRouteOf`): that file is downloaded
 * through the dashboard's own client — its credentials and active tenant —
 * and handed over as a `blob:` URL. `undefined` while it loads; if the
 * download fails, the URL itself, so the element shows its own error.
 */
export function useFileSrc(url: string | null | undefined): string | undefined {
  return useFileSource(url).src;
}

/**
 * [`useFileSrc`], with the content type the file route served the file as
 * (`undefined` for any other URL, or while it loads): a file-route URL has no
 * extension to tell a GIF from a video by. The first link to a file stays, and
 * `renew` takes a newer one (`useFirstLinks`): an element calls it once its
 * `src` no longer loads.
 */
export function useFileSource(newest: string | null | undefined): { src: string | undefined; mime: string | undefined; renew: () => boolean } {
  const { links: [url], renew } = useFirstLinks(newest ? [newest] : []);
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
      .catch(() => {
        if (!controller.signal.aborted) setFetched({ url, src: url });
      });
    return () => {
      controller.abort();
      if (objectUrl) URL.revokeObjectURL(objectUrl);
    };
  }, [url]);
  if (!url) return { src: undefined, mime: undefined, renew };
  if (!fileRouteOf(url)) return { src: url, mime: undefined, renew };
  return fetched?.url === url ? { src: fetched.src, mime: fetched.mime, renew } : { src: undefined, mime: undefined, renew };
}

/** `fetch` for a stored file, for the 3D viewer, which downloads its model
 *  itself: the file route goes through the dashboard's client, as above. */
export const fetchStoredFile = storedFileFetch((id, index, signal) => client.generations.downloadAsset(id, index, signal));
