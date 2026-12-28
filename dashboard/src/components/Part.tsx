import type { ReactNode } from 'react';

/** A part of a side panel, under its title. */
export default function Part({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section>
      <h4 className="part-title">{title}</h4>
      {children}
    </section>
  );
}
