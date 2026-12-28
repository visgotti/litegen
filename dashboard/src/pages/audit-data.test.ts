import { describe, expect, it } from 'vitest';
import type { AuditLogEntry } from '@litegen/sdk';
import { actorOf, changesOf, doneBy, pageOf, targetId, targetName, targetKind } from './audit-data';

const entry = (over: Partial<Omit<AuditLogEntry, 'before_json' | 'after_json'>>, before: unknown = null, after: unknown = null) => ({
  target_type: 'api_key', target_id: '362a475a-e782-441a-a438-f173d041a0b4', ...over,
  before_json: before && JSON.stringify(before), after_json: after && JSON.stringify(after),
}) as AuditLogEntry;

describe('what kind of thing an entry is about', () => {
  it('is said in the words the pages have for it', () => {
    expect(['api_key', 'app_limits', 'org_limits', 'end_user', 'provider'].map(target_type => targetKind({ target_type }))).toEqual(['API key', 'application limits', 'organization limits', 'end user', 'provider']);
  });
});

describe('what an entry is about', () => {
  it('is named by what the entry kept of it, which is all there is of what is gone', () => {
    expect(targetName(entry({}, { name: 'iOS app', public_id: 'pk_live_1' }), {})).toBe('iOS app');
    expect(targetName(entry({ target_type: 'membership' }, { email: 'vic@example.com', role: 'viewer' }), {})).toBe('vic@example.com');
    expect(targetName(entry({}, { name: 'old name' }, { name: 'new name' }), {}), 'renamed since').toBe('new name');
  });

  it('else by the name it has now, else by its id', () => {
    expect(targetName(entry({}), { '362a475a-e782-441a-a438-f173d041a0b4': 'Batch' })).toBe('Batch');
    expect(targetName(entry({ target_type: 'member_limits', target_id: 'o1:u1' }), { u1: 'mia@example.com' })).toBe('mia@example.com');
    expect(targetName(entry({}), {})).toBe('362a475a…');
    expect(targetName(entry({ target_type: 'provider', target_id: 'openai' }), {})).toBe('openai');
  });

  it('is found by its id alone, without the organization’s before it', () => {
    expect(targetId(entry({ target_type: 'end_user_limits', target_id: 'o1:cust:42' }))).toBe('cust:42');
    expect(targetId(entry({ target_id: 'k1' }))).toBe('k1');
  });

  it('has a page of its own, where there is one', () => {
    expect(pageOf(entry({ target_id: 'k1' }))).toBe('/keys?key=k1');
    expect(pageOf(entry({ target_type: 'key_limits', target_id: 'k1' }))).toBe('/budgets?key=k1');
    expect(pageOf(entry({ target_type: 'end_user', target_id: 'cust/1' }))).toBe('/end-users?id=cust%2F1');
    expect(pageOf(entry({ target_type: 'generation', target_id: 'litegen-img-1' }))).toBe('/logs?log=litegen-img-1');
    expect(pageOf(entry({ target_type: 'something new' }))).toBeNull();
  });
});

describe('who did it', () => {
  const by = (over: Partial<AuditLogEntry> & { actor_user_id?: string }) => ({ ...entry({}), actor_key_id: null, ...over }) as AuditLogEntry;

  it('is a person by the address they had, and an API key by its name', () => {
    expect(doneBy(by({ actor_label: 'adam@example.com', actor_user_id: 'u1' }), { u1: 'adam@new.example' })).toBe('adam@example.com');
    const key = by({ actor_label: '408f5021-487d-4f1a-800a-9c3302487075', actor_key_id: '408f5021-487d-4f1a-800a-9c3302487075', actor_user_id: 'u1' });
    expect(doneBy(key, { '408f5021-487d-4f1a-800a-9c3302487075': 'Deploy robot' })).toBe('Deploy robot');
    expect(doneBy(key, {})).toBe('key 408f5021…');
    expect(doneBy(by({ actor_label: 'master-key' }), {})).toBe('the master key');
    expect(doneBy(by({ actor_label: 'system' }), {})).toBe('LiteGen itself');
  });

  it('is asked for by the key, else by the account, whose address may be another since, else by what the entry says', () => {
    expect(actorOf(by({ actor_label: 'k1', actor_key_id: 'k1', actor_user_id: 'u1' }))).toBe('k1');
    expect(actorOf(by({ actor_label: 'adam@example.com', actor_user_id: 'u1' }))).toBe('u1');
    expect(actorOf(by({ actor_label: 'adam@example.com' }))).toBe('adam@example.com');
  });
});

describe('what an entry changed', () => {
  it('is each value that is another now', () => {
    expect(changesOf(entry({}, { max_budget_usd: 5, rpm_limit: 60, updated_at: 'a' }, { max_budget_usd: 10, rpm_limit: 60, updated_at: 'b' }))).toBe('max_budget_usd: 5 → 10');
    expect(changesOf(entry({}, { role: 'viewer', scopes: ['a'] }, { role: 'admin', scopes: ['a', 'b'] }))).toBe('role: viewer → admin, scopes: ["a"] → ["a","b"]');
    expect(changesOf(entry({}, { rpm_limit: null }, { rpm_limit: 60 }))).toBe('rpm_limit: none → 60');
  });

  it('compares what an entry has of both sides: one kept of a side alone changed from nothing, or to nothing, as little as it did', () => {
    // A key that was rotated, and an account that was deactivated.
    expect(changesOf(entry({}, { name: 'web', public_id: 'pk_live_1' }, { public_id: 'pk_live_2' }))).toBe('');
    expect(changesOf(entry({}, { email: 'vera@example.com' }, { is_active: false, role: 'viewer', email_verified: null }))).toBe('is_active: false, role: viewer');
    expect(changesOf(entry({}, { name: 'web', rpm_limit: 5 }, { rpm_limit: null })), 'what was taken off is there as nothing').toBe('rpm_limit: 5 → none');
  });

  it('is what something was made with, or what it was when it went', () => {
    expect(changesOf(entry({}, null, { owner: 'mia@example.com', rpm_limit: null, scopes: 'generate' }))).toBe('owner: mia@example.com, scopes: generate');
    expect(changesOf(entry({}, { role: 'viewer' }))).toBe('was role: viewer');
    expect(changesOf(entry({}))).toBe('');
  });

  it('leaves out what it is called, unless that changed: it is named beside it', () => {
    expect(changesOf(entry({}, null, { email: 'vic@example.com', role: 'viewer' }))).toBe('role: viewer');
    expect(changesOf(entry({}, { name: 'iOS app', public_id: 'pk_live_1' }))).toBe('');
    expect(changesOf(entry({}, { name: 'iOS app' }, { name: 'iOS app 5.x' }))).toBe('name: iOS app → iOS app 5.x');
  });

  it('leaves out what the gateway keeps for itself', () => {
    const limits = { max_budget_usd: 3, spend_usd: 0, follows_default: false, budget_reset_at: '2027-01-27T08:47:51Z', soft_budget_alerted_at: null };
    expect(changesOf(entry({}, null, limits))).toBe('max_budget_usd: 3');
    expect(changesOf(entry({}, { ...limits, spend_usd: 2.5 }, limits)), 'counted from nothing again').toBe('spend_usd: 2.5 → 0');
    expect(changesOf(entry({}, { ...limits, max_budget_usd: 0, spend_usd: 2.5 }))).toBe('was max_budget_usd: 0, spend_usd: 2.5');
  });

  it('is a text as it stands when it is no list of values, and said to be too large where the list left it out', () => {
    expect(changesOf(entry({}, null, 'plain'))).toBe('"plain"');
    expect(changesOf({ ...entry({}), left_out: ['after_json'] })).toBe('large: open to see');
  });
});
