import type { ReactNode } from 'react';
import { Trash2 } from 'lucide-react';

/** The last runs this browser kept, newest first. A press on one brings it back to the page. Test ids start with `tid`. */
export default function HistoryRows<T extends { id: string; prompt: string; timestamp: string }>({ title, tid, entries, busy, about, onOpen, onDelete, more }: {
  title: string;
  tid: string;
  entries: readonly T[];
  /** A run is under way, and the page is its own: none can be opened. */
  busy: boolean;
  /** What ran: a model, or how many. */
  about: (entry: T) => string;
  onOpen: (entry: T) => void;
  onDelete: (entry: T) => void;
  /** More buttons of an entry. */
  more?: (entry: T, i: number) => ReactNode;
}) {
  if (entries.length === 0) return null;
  return (
    <section className="card">
      <h3 className="card-title">{title}</h3>
      <div className="form-stack">
        {entries.toReversed().map((entry, i) => (
          <div key={entry.id} className="list-row openable" data-testid={`${tid}-row-${i}`} aria-disabled={busy} onClick={() => { if (!busy) onOpen(entry); }}>
            <button type="button" className="row-open history-prompt" disabled={busy}>{entry.prompt || 'no prompt'}</button>
            <span className="mg-muted mg-small nowrap"><code>{about(entry)}</code> · {new Date(entry.timestamp).toLocaleString()}</span>
            {more?.(entry, i)}
            <button type="button" className="btn btn-danger btn-small" data-testid={`${tid}-delete-${i}`} aria-label="Delete this run from the history" title="Delete"
              onClick={e => { e.stopPropagation(); onDelete(entry); }}>
              <Trash2 size={12} aria-hidden="true" />
            </button>
          </div>
        ))}
      </div>
    </section>
  );
}
