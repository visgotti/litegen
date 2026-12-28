import type { InputHTMLAttributes, ReactNode } from 'react';

/** A button that asks for a file of this computer. */
export default function Upload({ children, ...input }: { children: ReactNode } & Omit<InputHTMLAttributes<HTMLInputElement>, 'type' | 'className'>) {
  return (
    <label className="btn upload" aria-disabled={input.disabled}>
      {children}
      {/* See-through over its label, which shows the focus for it. */}
      <input type="file" {...input} />
    </label>
  );
}
