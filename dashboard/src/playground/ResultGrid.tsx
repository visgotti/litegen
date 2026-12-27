import { useState } from 'react';
import type { ResultTileState } from './types';
import LargeResult from './LargeResult';
import ResultTile from './ResultTile';

interface Props {
  tiles: ResultTileState[];
  onRerun: (modelId: string) => void;
  /** While a run is under way: one at a time. */
  rerunDisabled?: boolean;
  /** Take a result's request to Single mode. */
  onGoOn: (tile: ResultTileState) => void;
}

export default function ResultGrid({ tiles, onRerun, rerunDisabled, onGoOn }: Props) {
  const [opened, setOpened] = useState('');
  // Made again meanwhile, it is not there to be seen.
  const large = tiles.find(t => t.key === opened && t.status === 'done');
  if (tiles.length === 0) {
    return <div className="pg-grid-empty" data-testid="pg-grid-empty">No results yet</div>;
  }
  return (
    <>
      <div className="pg-grid" data-testid="pg-result-grid">
        {tiles.map(t => <ResultTile key={t.key} tile={t} onRerun={onRerun} rerunDisabled={rerunDisabled} onOpen={() => setOpened(t.key)} />)}
      </div>
      {large && <LargeResult tile={large} onClose={() => setOpened('')} onGoOn={() => onGoOn(large)} />}
    </>
  );
}
