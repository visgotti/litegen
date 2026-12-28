// Pure helpers behind the Budgets and End users pages: turning a limits form
// into a `LimitsInput`, and describing a budget's state. Kept free of React so
// they unit-test in node.
import type { EntityLimits, LimitsInput } from '@litegen/sdk';
import { statusOf } from '../errors';
import { numberIn, wholeIn } from '../numbers';
import { shortId } from './requests';

/** Budget windows offered in the editor, in LiteLLM's duration format. */
export const DURATION_OPTIONS: { value: string; label: string }[] = [
  { value: '', label: 'Lifetime (never resets)' },
  { value: '1h', label: 'Hourly' },
  { value: '1d', label: 'Daily' },
  { value: '1w', label: 'Weekly' },
  { value: '30d', label: 'Every 30 days' },
  { value: '1mo', label: 'Monthly' },
];

/** The editor's raw field values: everything is a string until submitted. */
export interface LimitsForm {
  maxBudget: string;
  softBudget: string;
  duration: string;
  rpm: string;
  maxParallel: string;
  /** Null allows every model, and a list of none allows none. */
  allowedModels: string[] | null;
}

export const EMPTY_FORM: LimitsForm = {
  maxBudget: '',
  softBudget: '',
  duration: '',
  rpm: '',
  maxParallel: '',
  allowedModels: null,
};

export function formFromLimits(l: EntityLimits | null | undefined): LimitsForm {
  if (!l) return { ...EMPTY_FORM };
  const num = (v: number | null | undefined) => (v === null || v === undefined ? '' : String(v));
  return {
    maxBudget: num(l.max_budget_usd),
    softBudget: num(l.soft_budget_usd),
    duration: l.budget_duration ?? '',
    rpm: num(l.rpm_limit),
    maxParallel: num(l.max_parallel_requests),
    allowedModels: l.allowed_models ?? null,
  };
}

/**
 * Validate the form and build the request body. Returns an error message
 * instead when a field is invalid, mirroring the server's own checks so the
 * user sees the problem before the round trip.
 */
export function limitsFromForm(f: LimitsForm, metadata?: unknown): LimitsInput | string {
  const max = numberIn(f.maxBudget, 'Max budget', { min: 0 });
  if (typeof max === 'string') return max;
  const soft = numberIn(f.softBudget, 'Soft budget', { min: 0 });
  if (typeof soft === 'string') return soft;
  if (max !== null && soft !== null && soft > max) return 'Soft budget must not exceed the max budget';
  const rpm = wholeIn(f.rpm, 'Requests / minute', { min: 1 });
  if (typeof rpm === 'string') return rpm;
  const parallel = wholeIn(f.maxParallel, 'Requests at once', { min: 1 });
  if (typeof parallel === 'string') return parallel;
  return {
    max_budget_usd: max,
    soft_budget_usd: soft,
    budget_duration: f.duration || null,
    rpm_limit: rpm,
    max_parallel_requests: parallel,
    allowed_models: f.allowedModels,
    metadata: (metadata ?? null) as LimitsInput['metadata'],
  };
}

/** Share of the hard budget used, 0–100 (null for an uncapped budget). */
export function budgetUsedPercent(l: Pick<EntityLimits, 'spend_usd' | 'max_budget_usd'>): number | null {
  if (l.max_budget_usd === null || l.max_budget_usd === undefined) return null;
  if (l.max_budget_usd <= 0) return 100;
  return Math.min(100, Math.max(0, (l.spend_usd / l.max_budget_usd) * 100));
}

/** Which models a limit allows, in few words. */
export function allowedLabel(models: string[] | null | undefined): string {
  if (!models) return 'all models';
  if (models.length === 0) return 'no model';
  return models.length === 1 ? '1 model' : `${models.length} models`;
}

/** What a limits row holds one to beside its budget: `60 requests a minute · 4 at once · 2 models`; '' for nothing. */
export function heldTo({ rpm_limit: rpm, max_parallel_requests: parallel, allowed_models: models }: Pick<EntityLimits, 'rpm_limit' | 'max_parallel_requests' | 'allowed_models'>): string {
  return [
    rpm != null && `${rpm.toLocaleString()} request${rpm === 1 ? '' : 's'} a minute`,
    parallel != null && `${parallel.toLocaleString()} at once`,
    models && allowedLabel(models),
  ].filter(Boolean).join(' · ');
}

/** Which models an allowlist names, in a sentence: the first few of many. */
export function namedModels(models: readonly string[], most = 5): string {
  if (models.length === 0) return 'no model';
  const named = models.length > most ? [...models.slice(0, most - 1), `${models.length - most + 1} more`] : models;
  return new Intl.ListFormat('en').format(named);
}

export type BudgetState = 'ok' | 'warning' | 'exhausted' | 'uncapped';

/** Traffic-light state: warning once the soft budget is crossed or 80% is used. */
export function budgetState(l: Pick<EntityLimits, 'spend_usd' | 'max_budget_usd' | 'soft_budget_usd'>): BudgetState {
  const pct = budgetUsedPercent(l);
  if (pct === null) {
    if (l.soft_budget_usd !== null && l.soft_budget_usd !== undefined && l.spend_usd >= l.soft_budget_usd) return 'warning';
    return 'uncapped';
  }
  if (pct >= 100) return 'exhausted';
  if (pct >= 80 || (l.soft_budget_usd != null && l.spend_usd >= l.soft_budget_usd)) return 'warning';
  return 'ok';
}

export function durationLabel(d: string | null | undefined): string {
  if (!d) return 'Lifetime';
  return DURATION_OPTIONS.find(o => o.value === d)?.label ?? d;
}

/** Whom a row of the all-limits table holds: by the name the server has for them, else by id. The key of somebody else has none for the reader. */
export function entityLabel({ entity_type, entity_id, entity_name }: Pick<EntityLimits, 'entity_type' | 'entity_id' | 'entity_name'>): string {
  if (entity_type === 'org_cap') return 'set by its operator';
  const id = entity_type === 'member' || entity_type === 'end_user' ? entity_id.slice(entity_id.indexOf(':') + 1) : entity_id;
  if (entity_type === 'end_user' && entity_name && entity_name !== id) return `${id} (${entity_name})`;
  return entity_name ?? (entity_type === 'key' ? `key ${shortId(id)}` : id);
}

/** Treat a 404 as "no limits set"; rethrow anything else. */
export async function orNull<T>(p: Promise<T>): Promise<T | null> {
  try {
    return await p;
  } catch (e) {
    if (statusOf(e) === 404) return null;
    throw e;
  }
}
