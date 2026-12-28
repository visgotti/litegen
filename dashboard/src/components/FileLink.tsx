import type { ReactNode } from 'react';
import { saveFile } from '../download';
import { statusOf } from '../errors';
import { fileRouteOf } from '../file-route';
import { useAction } from '../hooks/useAction';
import { useFileLinks } from '../hooks/useApiAddress';
import { client } from '../sdk-client';
import { withExtension, type FilePlace } from './result-file';

/** Whether a link to `url` saves nothing: a browser heeds `download` for the page's own origin only. */
const isElsewhere = (url: string) => URL.canParse(url, window.location.href) && new URL(url, window.location.href).origin !== window.location.origin;

/**
 * Downloads a stored file as `name`. A private application's files are behind
 * litegen's own route, which wants the dashboard's credentials and
 * organization: a link can carry neither, so that file is fetched first and
 * then saved. So is one kept at another origin, in a bucket or a vendor's
 * storage, where the caller knows its `place`; without one, a link opens it.
 */
export default function FileLink({ url, name, place, opens, testid, label, className, children }: {
  url: string;
  name: string;
  place?: FilePlace;
  /** Opened in a tab rather than saved, where a link can do that. */
  opens?: boolean;
  testid?: string;
  /** For a screen reader, when the children say too little. */
  label?: string;
  className?: string;
  children: ReactNode;
}) {
  const save = useAction();
  const { here, given } = useFileLinks();
  // Saved, it comes from where this page is; opened, its address is there to be handed on.
  const link = opens ? given(url) : here(url);
  const route = fileRouteOf(url) ?? (place && !opens && isElsewhere(link) ? place : null);
  if (!route) {
    // A new tab keeps the dashboard open.
    return <a href={link} className={className} download={opens ? undefined : name} target="_blank" rel="noopener noreferrer" data-testid={testid} aria-label={label}>{children}</a>;
  }
  return (
    <>
      <button type="button" className={className ?? 'link-button'} data-testid={testid} aria-label={label} disabled={save.busy}
        onClick={() => void save.run(async () => {
          try {
            const file = await client.generations.downloadAsset(route.generationId, route.index);
            saveFile(file, withExtension(name, file.type));
          } catch (e) {
            // Some storage litegen only points to, and it lets no page read what it holds.
            if (statusOf(e) === undefined && !fileRouteOf(url)) throw new Error('It is kept where this page can’t read it. Open it, and save it from there.');
            throw e;
          }
        })}>
        {children}
      </button>
      {save.error && <span className="said-no" role="alert"> {save.error}</span>}
    </>
  );
}
