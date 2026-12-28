import { Link } from 'react-router-dom';
import type { EntityLimits, LimitsListResponse } from '@litegen/sdk';
import Card from './Card';
import { BudgetMeter } from './LimitsEditor';
import Table from './Table';
import { heldTo } from './limits';

/** What each budget is to the key whose requests it holds. */
const WHOSE: Record<EntityLimits['entity_type'], string> = {
  key: 'Its budget', member: 'The budget of whoever it belongs to', app: 'The budget of its application', org: 'The budget of its organization',
  org_cap: 'What this gateway lets its organization use', end_user: 'The budget of the end user',
};

/** What an API key may still spend and how often it may ask, with all else that its requests are held to: for whoever signed in with it. */
export default function KeyAllowance({ mine: { key, data, models_restricted_by: restricted }, busy }: { mine: LimitsListResponse; busy?: boolean }) {
  if (!key) return null;
  const quota = { whose: 'Its quota', limits: { spend_usd: key.tokens_used, max_budget_usd: key.token_quota, rpm_limit: key.rpm_limit } };
  const by = restricted?.map(who => (who === 'org' ? 'organization' : 'application')).join(' and its ');
  return (
    <Card title="What this key may use" testid="overview-key">
      <Table stacks rows={[quota, ...data.map(limits => ({ whose: WHOSE[limits.entity_type], limits }))]} idOf={r => r.whose} busy={busy} empty=""
        columns={[
          { head: 'Held by', cell: r => r.whose },
          { head: 'Spent', cell: r => <div className="budget-cell"><BudgetMeter limits={r.limits} /></div> },
          { head: 'At most', cell: r => heldTo(r.limits) || '—' },
        ]} />
      {by && <p className="hint">Its {by} may use some models only: <Link to="/models">Models</Link> lists them.</p>}
    </Card>
  );
}
