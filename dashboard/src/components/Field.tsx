import type { ReactNode } from 'react';
import { useIntoView } from '../hooks/useIntoView';

/** A control under its name, tied to it by nesting; under it what to know of it (`note`), or why what it holds was refused, which comes into view. */
export default function Field({ label, title, note, error = '', children }: { label: ReactNode; title?: string; note?: ReactNode; error?: string; children: ReactNode }) {
  const said = useIntoView<HTMLSpanElement>(error);
  return (
    <label className="field" title={title}>
      <span className="field-label">{label}</span>
      {children}
      {error ? <span ref={said} className="said-no" role="alert">{error}</span> : note && <span className="field-note">{note}</span>}
    </label>
  );
}
