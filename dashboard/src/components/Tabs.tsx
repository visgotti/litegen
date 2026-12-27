import { useRef, type KeyboardEvent } from 'react';

/** A row of tabs: a click or the arrow keys pick one. Each has the test id `${testid}-${value}`. */
export default function Tabs<T extends string>({ label, testid, tabs, value, onChange, pills }: {
  /** What the tabs choose between, for a screen reader. */
  label: string;
  testid: string;
  tabs: ReadonlyArray<{ value: T; label: string }>;
  value: T;
  onChange: (value: T) => void;
  pills?: boolean;
}) {
  const row = useRef<HTMLDivElement>(null);
  const move = (e: KeyboardEvent) => {
    const at = tabs.findIndex(t => t.value === value);
    const to = { ArrowRight: at + 1, ArrowLeft: at - 1, Home: 0, End: tabs.length - 1 }[e.key];
    if (to === undefined) return;
    e.preventDefault();
    const next = (to + tabs.length) % tabs.length;
    onChange(tabs[next].value);
    row.current?.querySelectorAll<HTMLElement>('[role=tab]')[next]?.focus();
  };
  return (
    <div ref={row} className={pills ? 'tabs tabs-pills' : 'tabs'} role="tablist" aria-label={label} onKeyDown={move}>
      {tabs.map(t => (
        <button key={t.value} type="button" role="tab" className="tab" aria-selected={t.value === value} tabIndex={t.value === value ? 0 : -1}
          data-testid={`${testid}-${t.value}`} onClick={() => onChange(t.value)}>
          {t.label}
        </button>
      ))}
    </div>
  );
}
