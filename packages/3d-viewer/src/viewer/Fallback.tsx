import { PlainLink, type FileLinkComponent } from '../link';
import type { ViewerFailure } from './MeshViewer';

/** The one presentation for every way the viewer can't show a model: the
 *  file is still downloadable, so it degrades to a link rather than an empty
 *  box. Retry is offered only where a second attempt can help. */
export default function Fallback({ reason, message, href, fileName, link: Link = PlainLink, testId, onRetry }: {
  reason: ViewerFailure;
  message: string;
  href: string | null;
  fileName: string;
  link?: FileLinkComponent;
  testId?: string;
  onRetry?: () => void;
}) {
  return (
    <div role="alert" className="mv-fallback" data-reason={reason} data-testid={testId ? `${testId}-fallback` : undefined}>
      <span>{message}</span>
      <span className="mv-fallback-actions">
        {href && <Link href={href} fileName={fileName} testId={testId ? `${testId}-fallback-link` : undefined}>Download {fileName}</Link>}
        {onRetry && (
          <button type="button" className="btn btn-secondary mv-retry" data-testid={testId ? `${testId}-retry` : undefined} onClick={onRetry}>
            Retry
          </button>
        )}
      </span>
    </div>
  );
}
