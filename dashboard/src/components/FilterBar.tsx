import { useId, useState, type FormEvent, type ReactNode } from 'react';
import type { ListFilters } from '../hooks/useListFilters';
import Field from './Field';

/** `group`: under which head it stands, where the choices are of several kinds. */
export type Choice = string | { value: string; label: string; group?: string };

/** One thing a list is narrowed by, under the name its address and the API have for it. */
export interface Filter<K extends string> {
  name: K;
  label: string;
  /** What to choose from: any other value it has, out of a link, is offered too. */
  choices?: readonly Choice[];
  /** What is suggested while one types. */
  suggested?: readonly string[];
  /** A day, and unless it takes whole days only (`day`), a time of it if one likes: `2026-12-01`, `2026-12-01T09:05`. */
  when?: boolean | 'day';
  placeholder?: string;
}

const valueOf = (c: Choice) => (typeof c === 'string' ? c : c.value);
const labelOf = (c: Choice) => (typeof c === 'string' ? c : c.label);
const groupOf = (c: Choice) => (typeof c === 'string' ? undefined : c.group);

function Options({ choices }: { choices: readonly Choice[] }) {
  const option = (c: Choice) => <option key={valueOf(c)} value={valueOf(c)}>{labelOf(c)}</option>;
  const groups = [...new Set(choices.map(groupOf))].filter(g => g !== undefined);
  return <>{choices.filter(c => groupOf(c) === undefined).map(option)}{groups.map(g => <optgroup key={g} label={g}>{choices.filter(c => groupOf(c) === g).map(option)}</optgroup>)}</>;
}

/**
 * What a list is narrowed by, above it: the same bar for every list. What is typed or chosen holds once it is applied,
 * and stands in the address. On a phone the bar folds away behind a button that says how many are set.
 */
export default function FilterBar<K extends string>({ testid, list, filters, children }: {
  testid: string;
  list: ListFilters<K>;
  filters: ReadonlyArray<Filter<K> | false | undefined>;
  /** More of the bar, before its buttons. */
  children?: ReactNode;
}) {
  const [open, setOpen] = useState(false);
  const id = useId();
  const offered = filters.filter(f => !!f);
  const set = offered.filter(f => list.changed.includes(f.name)).length;
  const submit = (e: FormEvent) => { e.preventDefault(); list.apply(); setOpen(false); };

  const control = (f: Filter<K>) => {
    const [tid, value] = [`${testid}-filter-${f.name}`, list.draft[f.name]];
    const change = (now: string) => list.set({ [f.name]: now } as Partial<Record<K, string>>);
    if (f.choices) {
      const missing = value !== '' && !f.choices.some(c => valueOf(c) === value);
      return (
        <select className="input" data-testid={tid} value={value} onChange={e => change(e.target.value)}>
          <option value="">{f.placeholder ?? 'All'}</option>
          <Options choices={f.choices} />
          {missing && <option value={value}>{value}</option>}
        </select>
      );
    }
    // Out of a link it may be a time of that day, which the page says where it says what it shows.
    if (f.when === 'day') return <input className="input" type="date" data-testid={tid} value={value.slice(0, 10)} onChange={e => change(e.target.value)} />;
    if (f.when) {
      const [day = '', time = ''] = value.split('T');
      const at = (d: string, t: string) => change(d && t ? `${d}T${t}` : d);
      return (
        <span className="when">
          <input className="input" type="date" data-testid={tid} value={day} onChange={e => at(e.target.value, time)} />
          <input className="input" type="time" aria-label={`${f.label}, the time if not the whole day`} data-testid={`${tid}-time`} disabled={!day} value={time} onChange={e => at(day, e.target.value)} />
        </span>
      );
    }
    return (
      <>
        <input className="input" data-testid={tid} value={value} placeholder={f.placeholder ?? 'any'} list={f.suggested && `${id}-${f.name}`} onChange={e => change(e.target.value)} />
        {f.suggested && <datalist id={`${id}-${f.name}`}>{f.suggested.map(s => <option key={s} value={s} />)}</datalist>}
      </>
    );
  };

  const field = (f: Filter<K>) => <Field key={f.name} label={f.label}>{control(f)}</Field>;

  return (
    <>
      <button type="button" className="btn filter-toggle" data-testid={`${testid}-filters`} aria-expanded={open} onClick={() => setOpen(now => !now)}>Filters{set > 0 ? ` (${set} set)` : ''}</button>
      <form className={open ? 'filter-bar open' : 'filter-bar'} onSubmit={submit}>
        {offered.filter(f => f.when !== true).map(field)}
        {offered.some(f => f.when === true) && <div className="filter-times">{offered.filter(f => f.when === true).map(field)}</div>}
        {children}
        <span className="filter-actions">
          <button type="submit" className="btn btn-primary" data-testid={`${testid}-filter-apply`}>Apply</button>
          <button type="button" className="btn" data-testid={`${testid}-filter-clear`} onClick={() => { list.clear(); setOpen(false); }}>Clear</button>
        </span>
      </form>
    </>
  );
}
