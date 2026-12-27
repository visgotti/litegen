import Modal from '../components/Modal';
import ModelPreview from '../components/ModelPreview';
import PackageDownloads from '../components/PackageDownloads';
import Picture from '../components/Picture';
import ResultLinks from '../components/ResultLinks';
import VideoResult from '../components/VideoResult';
import { validAssets } from '../components/model3d-assets';
import { tookText } from '../dates';
import { formatCost } from '../money';
import { fileOfTile } from './tile-file';
import type { ResultTileState } from './types';

/** One result of a Compare run as large as the window allows, with what to do with it. */
export default function LargeResult({ tile, onClose, onGoOn }: {
  tile: ResultTileState;
  onClose: () => void;
  /** Take its request to Single mode, where the model has all its controls. */
  onGoOn: () => void;
}) {
  const { modelId, mediaType, url, costUsd, latencyMs } = tile;
  const seed = 'seed' in tile.request ? tile.request.seed : undefined;
  const assets = validAssets(tile.assets);
  const said = [costUsd != null && formatCost(costUsd), latencyMs != null && tookText(latencyMs), seed != null && `seed ${seed}`].filter(Boolean).join(' · ');
  return (
    <Modal title={<code>{modelId}</code>} testid="large-result" width={1100} onClose={onClose}>
      <div className="large-result">
        {mediaType === 'model3d' ? (
          <>
            <ModelPreview assets={assets} testId="large-result-mesh" />
            <PackageDownloads assets={assets} testId="large-result-packages" />
          </>
        ) : mediaType === 'video' ? <VideoResult url={url!} testId="large-result-video" autoPlay />
          : <Picture className="media" url={url} b64={tile.b64_json} mime={tile.content_type} alt={modelId} testid="large-result-image" />}
      </div>
      {said && <p className="mg-muted large-result-said">{said}</p>}
      <div className="modal-actions">
        {/* A mesh's files have their links beside them, each its own. */}
        {mediaType !== 'model3d' && (
          <ResultLinks testid="large-result" file={fileOfTile(tile)} />
        )}
        <button type="button" className="btn btn-secondary btn-small" data-testid="large-result-go-on" onClick={onGoOn}>Continue in Single mode</button>
        <button type="button" className="btn btn-secondary btn-small" data-testid="large-result-close" data-autofocus onClick={onClose}>Close</button>
      </div>
    </Modal>
  );
}
