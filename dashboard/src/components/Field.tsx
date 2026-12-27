import type { ReactNode } from 'react';

/** A control under its label, tied to it by nesting. `small` is for dense forms and filters. */
export default function Field({ label, small, children }: { label: ReactNode; small?: boolean; children: ReactNode }) {
  return (
    <label className={small ? 'field field-small' : 'field'}>
      <span className="field-label">{label}</span>
      {children}
    </label>
  );
}
