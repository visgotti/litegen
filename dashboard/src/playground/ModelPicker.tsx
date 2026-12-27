import { useMemo, useState } from 'react';
import type { ModelInfo } from '@litegen/sdk';
import { availabilityOf, byProvider, choices } from '../components/model-list';
import ModelLine from './ModelLine';

/** Availability glyph + label shown as a small dot beside each model id. */
const DOT: Record<string, string> = { live: '●', mock: '◇', setup: '○' };
const DOT_LABEL: Record<string, string> = { live: 'ready to use', mock: 'a free test model', setup: 'not usable here yet' };

/** Curated, distinct-on-dark palette. Providers map here by a stable hash so
 *  colors stay consistent and new providers get a color with zero maintenance. */
const PALETTE = [
  '#58a6ff', '#bc8cff', '#f778ba', '#ff7b72', '#ffa657', '#e3b341',
  '#7ee787', '#39c5cf', '#a5d6ff', '#d2a8ff', '#ffbedd', '#79c0ff',
  '#56d4dd', '#f0883e', '#db61a2', '#6cb6ff',
];

function providerColor(provider: string): string {
  let h = 0;
  for (let i = 0; i < provider.length; i++) h = (h * 31 + provider.charCodeAt(i)) >>> 0;
  return PALETTE[h % PALETTE.length];
}

/** The models to compare: boxes to tick, a provider's all at once. The usable ones come first; the others wait behind a button, as in `ModelField`. */
export default function ModelPicker({ models, selected, onToggle, onToggleGroup }: {
  models: readonly ModelInfo[];
  selected: string[];
  onToggle: (id: string) => void;
  onToggleGroup: (ids: string[]) => void;
}) {
  const [filter, setFilter] = useState('');
  const [all, setAll] = useState(false);
  const { usable, others } = useMemo(() => choices(models, filter), [models, filter]);
  const selectedSet = new Set(selected);
  const folded = !all && filter.trim() === '' && usable.length > 0;
  // What is ticked stays in sight, wherever it came from.
  const shown = folded ? others.filter(m => selectedSet.has(m.id)) : others;
  const groups = byProvider([...usable, ...shown]);
  const hidden = others.length - shown.length;

  return (
    <div className="pg-picker" data-testid="pg-model-picker">
      <input className="input" type="search" data-testid="pg-model-filter" placeholder="Find models: a name, “video”, “3d”…" aria-label="Find models"
        value={filter} onChange={e => setFilter(e.target.value)} />
      <div className="pg-picker-count" data-testid="pg-selected-count">{selected.length} selected</div>
      <div className="pg-picker-list">
        {groups.map(g => {
          const color = providerColor(g.provider);
          const ids = g.models.map(m => m.id);
          const allSelected = ids.every(id => selectedSet.has(id));
          return (
            <div key={g.provider} className="pg-provider-group">
              <button type="button" className="pg-provider-header"
                data-testid={`pg-provider-${g.provider}`}
                onClick={() => onToggleGroup(ids)}
                title={allSelected ? `Deselect all ${g.provider}` : `Select all ${g.provider}`}>
                <span className="pg-provider-badge"
                  style={{ color, borderColor: color, background: `${color}1f` }}>
                  {g.provider}
                </span>
                {allSelected && <span className="pg-all-badge" data-testid={`pg-all-${g.provider}`}>ALL</span>}
              </button>
              {g.models.map(m => {
                const av = availabilityOf(m);
                return (
                  <label key={m.id} className="pg-picker-row" data-testid={`pg-model-${m.id}`}>
                    <input type="checkbox" checked={selectedSet.has(m.id)} onChange={() => onToggle(m.id)} />
                    <span className={`pg-avail-dot pg-avail-${av}`} title={DOT_LABEL[av]}>{DOT[av]}</span>
                    <ModelLine model={m} />
                  </label>
                );
              })}
            </div>
          );
        })}
        {groups.length === 0 && filter.trim() !== '' && <p className="mg-muted">No model matches “{filter.trim()}”.</p>}
      </div>
      {hidden > 0 && (
        <button type="button" className="link-button" data-testid="pg-models-more" onClick={() => setAll(true)}>Show the {hidden.toLocaleString()} that can’t be used here yet</button>
      )}
    </div>
  );
}
