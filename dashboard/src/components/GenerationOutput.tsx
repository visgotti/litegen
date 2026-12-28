import type { ReactNode } from 'react';
import type { Generation } from '@litegen/sdk';
import { fileOf } from '../file-route';
import ModelPreview from './ModelPreview';
import PackageDownloads from './PackageDownloads';
import Picture from './Picture';
import ResultFacts from './ResultFacts';
import ResultLinks from './ResultLinks';
import VideoResult from './VideoResult';
import { filesDeleted, keptUntil } from './generation-output';
import { assetsOf } from './model3d-assets';
import { storedFile } from './result-file';

function clampPercent(n: unknown): number {
  return typeof n === 'number' && Number.isFinite(n) ? Math.min(100, Math.max(0, Math.round(n))) : 0;
}

function InFlight({ generation }: { generation: Generation }) {
  const pct = clampPercent(generation.progress);
  const label = generation.status === 'pending' ? 'Pending' : 'Processing';
  return (
    <div data-testid={`generation-output-${generation.status}`} className="notice">
      {label}… <span className="muted">{pct}%</span>
      <div className="meter-track" role="progressbar" aria-label={`Generation ${label.toLowerCase()}`} aria-valuemin={0} aria-valuemax={100} aria-valuenow={pct}>
        <div className="meter-fill" style={{ width: `${pct}%` }} />
      </div>
    </div>
  );
}

function Completed({ generation, mediaTestId }: { generation: Generation; mediaTestId?: string }) {
  if (generation.media_type === 'model3d') {
    // Checked before the result_url guard: 3D media lives in metadata.assets,
    // and a completed row with no mesh must reach ModelPreview's own
    // contract-violation state rather than a generic "no output".
    const assets = assetsOf(generation);
    return (
      <>
        <ModelPreview assets={assets} testId={mediaTestId ?? 'generation-output-3d'} />
        <PackageDownloads assets={assets} testId="generation-output-packages" />
      </>
    );
  }
  const file = storedFile(generation);
  if (!file) return <div className="muted">The generation completed but recorded no result URL.</div>;
  const { url } = file;
  return (
    <>
      {generation.media_type === 'video' ? <VideoResult key={fileOf(url)} url={url} testId={mediaTestId} />
        : <Picture className="media" url={url} testid={mediaTestId ?? 'generation-output-image'} alt="Generated output" />}
      <ResultLinks file={file} testid={mediaTestId ?? 'generation-output'} />
    </>
  );
}

function byStatus(generation: Generation, mediaTestId?: string): ReactNode {
  // Widened to string: the wire value is not type-checked, so the default
  // branch must be reachable (switching on the union would narrow it to never).
  const status: string = generation.status;
  switch (status) {
    case 'pending':
    case 'processing':
      return <InFlight generation={generation} />;
    case 'failed':
      return (
        <div data-testid="generation-output-failed" className="notice notice-bad">
          <strong>Generation failed:</strong> {generation.error_message || 'No reason was recorded.'}
        </div>
      );
    case 'cancelled':
      return (
        <div data-testid="generation-output-cancelled" className="notice notice-warn">
          This generation was cancelled.
          {generation.error_message && <div className="muted">{generation.error_message}</div>}
        </div>
      );
    case 'completed':
      return (
        <div data-testid="generation-output-completed">
          <Completed generation={generation} mediaTestId={mediaTestId} />
          <ResultFacts keptUntil={keptUntil(generation)} />
        </div>
      );
    default:
      // An unknown status must say so rather than render nothing.
      return (
        <div data-testid="generation-output-error" className="notice notice-bad">
          <strong>Unrecognised generation status:</strong> {status}
        </div>
      );
  }
}

/** One generation's result, or where it stands: the one way every page shows it. `mediaTestId` names the image, video or 3D inspector itself. */
export default function GenerationOutput({ generation, mediaTestId }: { generation: Generation; mediaTestId?: string }) {
  const gone = filesDeleted(generation);
  return gone ? <div data-testid="generation-output-deleted" className="notice">{gone}</div> : byStatus(generation, mediaTestId);
}
