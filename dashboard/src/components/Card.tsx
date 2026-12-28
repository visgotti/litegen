import type { ReactNode, Ref } from 'react';

/** A box of a page: what it is, at the other end of that line what belongs to all of it (`beside`), a sentence on it, and what it holds. */
export default function Card({ title, titleId, beside, about, testid, ref, busy, className, children }: {
  title: ReactNode;
  /** For the control in it that the title names. */
  titleId?: string;
  beside?: ReactNode;
  about?: ReactNode;
  testid?: string;
  ref?: Ref<HTMLElement>;
  /** What it shows answers the question before. */
  busy?: boolean;
  className?: string;
  children?: ReactNode;
}) {
  return (
    <section ref={ref} className={className ? `card ${className}` : 'card'} data-testid={testid} aria-busy={busy}>
      <div className="card-head"><h3 id={titleId} className="card-title">{title}</h3>{beside}</div>
      {about && <p className="hint">{about}</p>}
      {children}
    </section>
  );
}
