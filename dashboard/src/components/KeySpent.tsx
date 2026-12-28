import type { ApiKeyInfo } from '@litegen/sdk';
import { budgetOf, spentText } from '../pages/key-quota';
import Meter from './Meter';
import Total from './Total';
import When from './When';

/** What a key has spent: of the budget that stops it first, with when that starts again, if it does; or in all, where nothing stops it. */
export default function KeySpent({ of: k }: { of: ApiKeyInfo }) {
  const budget = budgetOf(k);
  if (!budget) return <Total usd={k.tokens_used} />;
  return (
    <>
      <span className="nowrap">{spentText(budget)}</span>
      {budget.budget_reset_at && <div className="muted small nowrap">resets <When at={budget.budget_reset_at} as="in" /></div>}
      <Meter of={budget} />
    </>
  );
}
