import type { EntityLimits } from '@litegen/sdk';
import { budgetState, budgetUsedPercent } from './limits';

/** How much of a budget is spent, as a bar whose colour says how near its end is; nothing for one without an end. */
export default function Meter({ of }: { of: Pick<EntityLimits, 'spend_usd' | 'max_budget_usd' | 'soft_budget_usd'> }) {
  const percent = budgetUsedPercent(of);
  return percent !== null && <div className="meter-track"><div className={`meter-fill ${budgetState(of)}`} style={{ width: `${percent}%` }} /></div>;
}
