import { useState } from 'react';

/** Longer than this, a list of models gets a box to find one in. */
const FILTER_FROM = 12;

/** Models to tick, by id. Each box has the test id `${testid}-${id}`. */
export default function ModelChecklist({ testid, ids, chosen, onChange, disabled, note }: {
  testid: string;
  ids: readonly string[];
  chosen: readonly string[];
  onChange: (chosen: string[]) => void;
  disabled?: boolean;
  /** Said beside a model, when there is something to say about it. */
  note?: (id: string) => string | undefined;
}) {
  const [filter, setFilter] = useState('');
  const shown = ids.filter(id => id.toLowerCase().includes(filter.trim().toLowerCase()));
  const on = new Set(chosen);
  return (
    <>
      {ids.length > FILTER_FROM && (
        <input className="input" type="search" placeholder="Filter models" aria-label="Filter models" data-testid={`${testid}-filter`} value={filter} onChange={e => setFilter(e.target.value)} />
      )}
      <div className="mg-model-list">
        {shown.map(id => (
          <label key={id}>
            <input type="checkbox" checked={on.has(id)} disabled={disabled} data-testid={`${testid}-${id}`}
              onChange={() => onChange(on.has(id) ? chosen.filter(m => m !== id) : [...chosen, id])} />
            <span>{id}{note?.(id) && <span className="mg-muted"> ({note(id)})</span>}</span>
          </label>
        ))}
        {shown.length === 0 && <span className="mg-muted">No model matches.</span>}
      </div>
    </>
  );
}
