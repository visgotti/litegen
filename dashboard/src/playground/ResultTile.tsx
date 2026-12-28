import { RotateCcw } from 'lucide-react';
import Elapsed from '../components/Elapsed';
import ModelViewer from '../components/ModelViewer';
import PackageDownloads from '../components/PackageDownloads';
import Picture from '../components/Picture';
import ResultLinks from '../components/ResultLinks';
import VideoResult from '../components/VideoResult';
import When from '../components/When';
import { meshOf, previewOf, validAssets } from '../components/model3d-assets';
import { tookText } from '../dates';
import { fileOf } from '../file-route';
import { formatCost } from '../money';
import { fileOfTile } from './tile-file';
import type { ResultTileState } from './types';

interface Props {
  tile: ResultTileState;
  onRerun: (modelId: string) => void;
  rerunDisabled?: boolean;
  /** See the result large, and keep it. */
  onOpen: () => void;
}

/** One result of a Compare run: where it stands, then the picture, the clip or the mesh, with what it took. */
export default function ResultTile({ tile, onRerun, rerunDisabled, onOpen }: Props) {
  const { modelId, status, costUsd, latencyMs, keptUntil, droppedParams } = tile;
  const seed = 'seed' in tile.request ? tile.request.seed : undefined;
  const missing = status === 'done' ? nothingMade(tile) : '';
  return (
    <div className="pg-tile" data-testid={`pg-tile-${modelId}`}>
      <div className="pg-tile-head">
        <code>{modelId}</code>
        <button type="button" className="btn btn-small" title={rerunDisabled ? 'Wait for the run to finish, or cancel it' : 'Run again'} aria-label={`Run ${modelId} again`}
          disabled={rerunDisabled} data-testid={`pg-tile-rerun-${modelId}`} onClick={() => onRerun(modelId)}><RotateCcw size={12} aria-hidden="true" /></button>
      </div>
      <div className="pg-tile-image">
        {status === 'queued' || status === 'running' ? (
          <span className="muted" data-testid={`pg-tile-spinner-${modelId}`}>⟳ {tile.mediaType === 'image' ? 'Generating…' : 'Submitting…'}{status === 'running' && <Elapsed />}</span>
        ) : status === 'polling' ? (
          <span className="muted" data-testid={`pg-tile-progress-${modelId}`}>⟳ Generating… {tile.progress ?? 0}%<Elapsed /></span>
        ) : status === 'error' || missing ? (
          <span className="said-no" data-testid={`pg-tile-error-${modelId}`}>⚠ {missing || tile.error}</span>
        ) : <Made tile={tile} onOpen={onOpen} />}
      </div>
      {status === 'done' && !missing && (
        <div className="pg-tile-actions">
          <div className="row-actions">
            <button type="button" className="btn btn-small" data-testid={`pg-tile-open-${modelId}`} onClick={onOpen}>Open large</button>
            <ResultLinks save file={fileOfTile(tile)} testid={`pg-tile-${modelId}`} />
          </div>
          <PackageDownloads assets={validAssets(tile.assets)} testId={`pg-tile-packages-${modelId}`} />
        </div>
      )}
      <div className="pg-tile-meta">
        {costUsd != null && <span>{formatCost(costUsd)}</span>}
        {latencyMs != null && <span>{tookText(latencyMs)}</span>}
        {seed != null && <span data-testid={`pg-tile-seed-${modelId}`}>seed {seed}</span>}
        {keptUntil && <span>kept until <When at={keptUntil} as="day" /></span>}
        {droppedParams && droppedParams.length > 0 && (
          <span className="note-warn" data-testid={`pg-tile-dropped-${modelId}`}
            title="Strict mode was off, so the server dropped these instead of rejecting the request">
            dropped: {droppedParams.join(', ')}
          </span>
        )}
      </div>
    </div>
  );
}

/** What a finished request that made nothing to show is told: its answer broke the promise a completed one makes. '' for every other. */
function nothingMade({ mediaType, url, b64_json, assets }: ResultTileState): string {
  if (mediaType === 'model3d') return meshOf(validAssets(assets), url) ? '' : 'completed without a mesh asset';
  return url || b64_json ? '' : `completed without ${mediaType === 'video' ? 'a clip' : 'an image'}`;
}

/** The result itself. A mesh is drawn small: several inspectors, each with its toolbar, would crowd the grid. */
function Made({ tile: { modelId, mediaType, url, b64_json, content_type, assets }, onOpen }: { tile: ResultTileState; onOpen: () => void }) {
  if (mediaType === 'model3d') {
    // Straight from the poll's answer: checked, not trusted.
    const files = validAssets(assets);
    const mesh = meshOf(files, url)!;
    return <ModelViewer src={mesh.url} poster={previewOf(files)?.url} format={mesh.format} testId={`pg-tile-mesh-${modelId}`} style={{ height: 240 }} />;
  }
  if (mediaType === 'video') return <VideoResult key={fileOf(url!)} url={url!} testId={`pg-tile-video-${modelId}`} autoPlay />;
  return (
    <button type="button" className="pg-tile-picture" aria-label={`Open the image of ${modelId} large`} onClick={onOpen}>
      <Picture url={url} b64={b64_json} mime={content_type} alt={modelId} testid={`pg-tile-img-${modelId}`} />
    </button>
  );
}
