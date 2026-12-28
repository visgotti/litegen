import { Fragment, type ReactNode } from 'react';
import { tookText } from '../dates';
import { formatCost } from '../money';
import When from './When';

/** What there is to say of a result, in a line under it: what it cost, how long it took, its seed, and until when its files are kept (`keptUntil`). */
export default function ResultFacts({ costUsd, tookMs, seed, keptUntil, testid }: {
  costUsd?: number | null;
  tookMs?: number;
  seed?: number | null;
  /** Nothing where they stay until somebody deletes them. */
  keptUntil?: string | null;
  testid?: string;
}) {
  const facts: ReactNode[] = [
    costUsd != null && formatCost(costUsd),
    tookMs != null && tookText(tookMs),
    seed != null && `seed ${seed}`,
    keptUntil && <>kept until <When at={keptUntil} as="day" /></>,
  ].filter(Boolean);
  if (facts.length === 0) return null;
  return <p className="hint" data-testid={testid}>{facts.map((fact, i) => <Fragment key={i}>{i > 0 && ' · '}{fact}</Fragment>)}</p>;
}
