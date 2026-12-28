import type { ReactNode } from 'react';
import { Link } from 'react-router-dom';

/** One figure: what it counts, how much that is, and what else to know of it. It leads to what was counted, where that is a list. */
export default function Stat({ label, tone, note, testid, to, children }: {
  label: string;
  /** Only for what is good or bad news. */
  tone?: 'green' | 'red';
  note?: ReactNode;
  testid?: string;
  to?: string;
  children: ReactNode;
}) {
  const card = (
    <>
      <div className="label">{label}</div>
      <div className={tone ? `value ${tone}` : 'value'} data-testid={testid}>{children}</div>
      {note && <div className="note">{note}</div>}
    </>
  );
  return to ? <Link className="stat-card" to={to}>{card}</Link> : <div className="stat-card">{card}</div>;
}
