import { useIntoView } from '../hooks/useIntoView';

/**
 * Why a read or a change failed, where it happened: one banner, with a Retry
 * for a read. A change's comes into view, since the button pressed may be far
 * down the page. A read's stays where it is: a list is read again by itself
 * too. `intoView` is for the other way round: a change with a Retry, or a read
 * that a press asked for.
 */
export default function ErrorBanner({ error, testid, onRetry, intoView = !onRetry }: {
  error: string;
  testid: string;
  onRetry?: () => void;
  intoView?: boolean;
}) {
  const ref = useIntoView<HTMLDivElement>(intoView ? error : '');
  if (!error) return null;
  return (
    <div ref={ref} className="alert alert-error alert-row" role="alert" data-testid={testid}>
      <span>{error}</span>
      {onRetry && (
        <button type="button" className="btn btn-secondary btn-small" data-testid={`${testid}-retry`} onClick={onRetry}>Retry</button>
      )}
    </div>
  );
}
