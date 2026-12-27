import { useEffect, useId, useMemo, useRef, useState, type FocusEvent, type KeyboardEvent } from 'react';
import { ChevronDown } from 'lucide-react';
import type { ModelInfo } from '@litegen/sdk';
import { availabilityOf, choices, type Availability } from '../components/model-list';
import ModelLine from './ModelLine';

/** The parts of the list, in the order `choices` gives them. */
const PARTS: Array<[Availability, string]> = [['live', 'Ready to use'], ['mock', 'Test models: free, no vendor is called'], ['setup', 'Not usable here yet']];

/**
 * The one model to run: a field that says which, and finds another by what is
 * typed into it. The usable ones come first; the others wait behind a button,
 * unless they are what was looked for, or all there is.
 */
export default function ModelField({ id, models, value, disabled, onChange }: {
  /** The field's own, for the label that names it. */
  id: string;
  models: readonly ModelInfo[];
  value: string;
  disabled: boolean;
  onChange: (id: string) => void;
}) {
  const listId = useId();
  const field = useRef<HTMLInputElement>(null);
  const [open, setOpen] = useState(false);
  const [typed, setTyped] = useState('');
  const [all, setAll] = useState(false);
  /** The option the arrow keys are on. */
  const [at, setAt] = useState(-1);

  const { usable, others } = useMemo(() => choices(models, typed), [models, typed]);
  const folded = !all && typed.trim() === '' && usable.length > 0 && others.length > 0;
  const shown = folded ? usable : [...usable, ...others];

  // The arrows may leave the part of the list that is in view.
  const active = open && at >= 0 ? `${listId}-${at}` : undefined;
  useEffect(() => { if (active) document.getElementById(active)?.scrollIntoView({ block: 'nearest' }); }, [active]);

  const show = () => {
    if (open) return;
    setOpen(true);
    setAt(shown.findIndex(m => m.id === value));
  };
  const close = () => { setOpen(false); setTyped(''); setAll(false); setAt(-1); };
  const pick = (m: ModelInfo) => {
    close();
    if (m.id !== value) onChange(m.id);
  };

  const onKey = (e: KeyboardEvent) => {
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      if (!open) return show();
      setAt(Math.min(shown.length - 1, Math.max(0, at + (e.key === 'ArrowDown' ? 1 : -1))));
    } else if (e.key === 'Enter' && open) {
      e.preventDefault();
      if (shown[at]) pick(shown[at]);
    } else if (e.key === 'Escape' && open) {
      e.preventDefault();
      close();
    }
  };
  const onBlur = (e: FocusEvent) => { if (!e.currentTarget.contains(e.relatedTarget)) close(); };

  return (
    <div className="pg-model-field" onBlur={onBlur}>
      <input ref={field} id={id} type="text" className="input" role="combobox" autoComplete="off" spellCheck={false} data-testid="playground-model"
        aria-expanded={open} aria-controls={open ? listId : undefined} aria-autocomplete="list" aria-activedescendant={active}
        // Open, it is a search: the model chosen shows behind it until something is typed.
        value={open ? typed : value} placeholder={(open && value) || 'Choose a model'} disabled={disabled}
        onFocus={e => e.target.select()} onClick={show} onKeyDown={onKey}
        onChange={e => { setOpen(true); setTyped(e.target.value); setAt(0); }} />
      <ChevronDown size={16} aria-hidden="true" />
      {open && (
        // A press in here leaves the focus in the field, or the list would close under it.
        <div className="pg-model-options" data-testid="playground-model-options" onMouseDown={e => e.preventDefault()}>
          <div id={listId} role="listbox" aria-label="Models">
            {PARTS.map(([state, head]) => {
              const from = shown.findIndex(m => availabilityOf(m) === state);
              return from >= 0 && (
                <div key={state} role="group" aria-label={head}>
                  <div className="pg-model-head" aria-hidden="true">{head}</div>
                  {shown.filter(m => availabilityOf(m) === state).map((m, i) => (
                    <div key={m.id} id={`${listId}-${from + i}`} role="option" aria-selected={m.id === value} className={from + i === at ? 'pg-model-option active' : 'pg-model-option'}
                      data-testid={`playground-model-option-${m.id}`} onClick={() => pick(m)}>
                      <ModelLine model={m} />
                    </div>
                  ))}
                </div>
              );
            })}
          </div>
          {shown.length === 0 && <p className="mg-muted">No model matches “{typed.trim()}”.</p>}
          {folded && (
            <button type="button" className="link-button" data-testid="playground-model-more" onClick={() => { setAll(true); field.current?.focus(); }}>
              Show the {others.length.toLocaleString()} that can’t be used here yet
            </button>
          )}
        </div>
      )}
    </div>
  );
}
