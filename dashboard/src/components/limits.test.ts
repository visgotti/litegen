import { describe, it, expect } from 'vitest';
import type { EntityLimits } from '@litegen/sdk';
import {
  EMPTY_FORM,
  allowedLabel,
  budgetState,
  budgetUsedPercent,
  durationLabel,
  entityLabel,
  formFromLimits,
  heldTo,
  limitsFromForm,
  namedModels,
} from './limits';

const row = (over: Partial<EntityLimits> = {}): EntityLimits => ({
  entity_type: 'org',
  entity_id: 'o1',
  org_id: 'o1',
  max_budget_usd: 10,
  soft_budget_usd: 8,
  budget_duration: '30d',
  spend_usd: 2.5,
  budget_reset_at: '2026-11-01T00:00:00Z',
  soft_budget_alerted_at: null,
  allowed_models: ['mock/image-gen'],
  max_parallel_requests: 4,
  rpm_limit: 60,
  metadata: null,
  created_at: '2026-10-01T00:00:00Z',
  updated_at: '2026-10-01T00:00:00Z',
  ...over,
});

describe('limits form', () => {
  it('round-trips a stored row', () => {
    const f = formFromLimits(row());
    expect(f).toEqual({ maxBudget: '10', softBudget: '8', duration: '30d', rpm: '60', maxParallel: '4', allowedModels: ['mock/image-gen'] });
    expect(limitsFromForm(f)).toEqual({
      max_budget_usd: 10,
      soft_budget_usd: 8,
      budget_duration: '30d',
      rpm_limit: 60,
      max_parallel_requests: 4,
      allowed_models: ['mock/image-gen'],
      metadata: null,
    });
  });

  it('turns blanks into nulls', () => {
    expect(formFromLimits(null)).toEqual(EMPTY_FORM);
    expect(limitsFromForm(EMPTY_FORM)).toEqual({
      max_budget_usd: null,
      soft_budget_usd: null,
      budget_duration: null,
      rpm_limit: null,
      max_parallel_requests: null,
      allowed_models: null,
      metadata: null,
    });
  });

  it('tells an allowlist of no model from none at all, and keeps it', () => {
    // Saved as `null`, whoever was shut out could use every model again.
    const shut = formFromLimits(row({ allowed_models: [] }));
    expect(limitsFromForm({ ...shut, maxBudget: '20' })).toMatchObject({ max_budget_usd: 20, allowed_models: [] });
    expect(limitsFromForm(formFromLimits(row({ allowed_models: null })))).toMatchObject({ allowed_models: null });
    expect([[], null, ['a'], ['a', 'b']].map(allowedLabel)).toEqual(['no model', 'all models', '1 model', '2 models']);
  });

  it('keeps metadata it is given', () => {
    const out = limitsFromForm(EMPTY_FORM, { team: 'growth' });
    expect(typeof out === 'object' && out.metadata).toEqual({ team: 'growth' });
  });

  it('rejects what the server would reject', () => {
    expect(limitsFromForm({ ...EMPTY_FORM, maxBudget: '-1' })).toMatch(/Max budget/);
    expect(limitsFromForm({ ...EMPTY_FORM, maxBudget: 'abc' })).toMatch(/Max budget/);
    expect(limitsFromForm({ ...EMPTY_FORM, softBudget: '-2' })).toMatch(/Soft budget/);
    expect(limitsFromForm({ ...EMPTY_FORM, maxBudget: '5', softBudget: '6' })).toMatch(/must not exceed/);
    expect(limitsFromForm({ ...EMPTY_FORM, rpm: '0' })).toMatch(/^Requests \/ minute/);
    expect(limitsFromForm({ ...EMPTY_FORM, rpm: '1.5' })).toMatch(/^Requests \/ minute/);
    expect(limitsFromForm({ ...EMPTY_FORM, maxParallel: '0' })).toMatch(/^Requests at once/);
  });
});

describe('budget state', () => {
  it('computes the used share', () => {
    expect(budgetUsedPercent(row())).toBe(25);
    expect(budgetUsedPercent(row({ spend_usd: 50 }))).toBe(100);
    expect(budgetUsedPercent(row({ max_budget_usd: null }))).toBeNull();
    expect(budgetUsedPercent(row({ max_budget_usd: 0, spend_usd: 0 }))).toBe(100);
  });

  it('maps to a traffic light', () => {
    expect(budgetState(row())).toBe('ok');
    expect(budgetState(row({ spend_usd: 8.5 }))).toBe('warning');
    expect(budgetState(row({ spend_usd: 8.1, soft_budget_usd: null }))).toBe('warning');
    expect(budgetState(row({ spend_usd: 10 }))).toBe('exhausted');
    expect(budgetState(row({ max_budget_usd: null, soft_budget_usd: null }))).toBe('uncapped');
    expect(budgetState(row({ max_budget_usd: null, soft_budget_usd: 1, spend_usd: 2 }))).toBe('warning');
  });
});

describe('formatting', () => {
  it('labels durations', () => {
    expect(durationLabel(null)).toBe('Lifetime');
    expect(durationLabel('1mo')).toBe('Monthly');
    expect(durationLabel('12h')).toBe('12h');
  });

  it('names whom a limit holds, by id without its org prefix where there is no name', () => {
    expect(entityLabel({ entity_type: 'member', entity_id: 'o1:u1', entity_name: 'jane@x.test' })).toBe('jane@x.test');
    expect(entityLabel({ entity_type: 'member', entity_id: 'o1:u1' })).toBe('u1');
    expect(entityLabel({ entity_type: 'end_user', entity_id: 'o1:cust:42', entity_name: 'cust:42' })).toBe('cust:42');
    expect(entityLabel({ entity_type: 'end_user', entity_id: 'o1:cust:42', entity_name: 'Jane & Co' })).toBe('cust:42 (Jane & Co)');
    expect(entityLabel({ entity_type: 'org', entity_id: 'o1', entity_name: 'Acme' })).toBe('Acme');
    expect(entityLabel({ entity_type: 'key', entity_id: '366e7b40-4b9f-42f0-b60e-d51bd1dd4e6d' }), 'somebody else’s').toBe('key 366e7b40…');
    expect(entityLabel({ entity_type: 'org_cap', entity_id: 'o1', entity_name: 'Acme' })).toBe('set by its operator');
  });
});

describe('the models an allowlist names', () => {
  it('are named, the first few of many', () => {
    expect(namedModels([])).toBe('no model');
    expect(namedModels(['a'])).toBe('a');
    expect(namedModels(['a', 'b'])).toBe('a and b');
    expect(namedModels(['a', 'b', 'c', 'd', 'e'])).toBe('a, b, c, d, and e');
    expect(namedModels(['a', 'b', 'c', 'd', 'e', 'f', 'g'])).toBe('a, b, c, d, and 3 more');
  });
});

describe('what a limits row holds one to beside its budget', () => {
  it('is said in few words, and nothing where there is nothing', () => {
    expect(heldTo({ rpm_limit: 1, max_parallel_requests: 4, allowed_models: ['a', 'b'] })).toBe('1 request a minute · 4 at once · 2 models');
    expect(heldTo({ rpm_limit: 1200, allowed_models: [] })).toBe('1,200 requests a minute · no model');
    expect(heldTo({ allowed_models: null })).toBe('');
  });
});
