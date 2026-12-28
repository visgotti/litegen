import { describe, expect, it } from 'vitest';
import type { KeyIdentity, MeOrg } from '@litegen/sdk';
import { actsIn, holds, keepsAccount, listsModels, missingFor, outranks, startOf, type PageNeeds, type Who } from './permissions';

// What a sign-in is offered: what the server says it may do. A person's
// permissions and outranked roles are those of the org they act in
// (`GET /v1/auth/me`), an API key's its own (`GET /v1/auth/key`).

const org = (role: string, permissions: string[], below: string[] = []): MeOrg => ({ id: 'acme', name: 'Acme', role, permissions, outranks: below });
const person = (o: MeOrg | null): Who => ({ kind: 'person', org: o });
const key = (permissions: string[], more: Partial<KeyIdentity> = {}): Who => ({
  kind: 'key', id: 'k1', name: 'Web app', scopes: ['generate'], org: { id: 'acme', name: 'Acme' }, app: { id: 'web', name: 'Web' }, permissions, operator: false, ...more,
});
const GATEWAY = ['system:config', 'cache:clear', 'audit:read', 'org:read'];
const hostedMaster = key([...GATEWAY, 'user:read:any'], { id: null, name: null, org: null, app: null, operator: true });
const singleMaster = key([...GATEWAY, 'user:read:any', 'key:read:any', 'generation:create'], { id: null, name: null, operator: true });
const singleAdminKey = key([...GATEWAY, 'key:read:any', 'generation:create'], { name: 'Ops', operator: true });

describe('the application somebody acts in', () => {
  it('is the one that a person has chosen, and a key’s own, the master key’s of a gateway of one organization too', () => {
    expect(actsIn(person(org('member', [])), 'staging')).toBe('staging');
    expect(actsIn(person(null), null)).toBeNull();
    expect([key([]), singleMaster].map(who => actsIn(who, null))).toEqual(['web', 'web']);
    expect(actsIn(hostedMaster, null), 'it acts in none').toBeNull();
  });
});

describe('a person', () => {
  it("is offered the active org's served permissions, whatever the role says", () => {
    expect(holds(person(org('viewer', ['generation:create'])), 'generation:create')).toBe(true);
    expect(holds(person(org('owner', [])), 'org:write')).toBe(false);
    expect(holds(person(org('owner', ['org:write'])), 'system:config'), 'a hosted Owner').toBe(false);
  });

  it('is offered nothing without an org, or before anyone is known', () => {
    expect(holds(person(null), 'user:read:self')).toBe(false);
    expect(holds(null, 'org:read')).toBe(false);
    expect(outranks(person(null))).toEqual([]);
  });

  it('keeps their account in no org on a hosted gateway, not where the one org was the gateway’s', () => {
    expect([true, null, false].map(hosted => keepsAccount(person(null), hosted)), 'offered until the gateway says').toEqual([true, true, false]);
    expect(keepsAccount(person(org('viewer', [])), false)).toBe(true);
    expect(keepsAccount(singleMaster, false), 'a key has none').toBe(false);
  });

  it('acts on the roles the server says they outrank', () => {
    expect(outranks(person(org('admin', [], ['member', 'viewer'])))).toEqual(['member', 'viewer']);
    expect(outranks(person(org('member', [])))).toEqual([]);
  });
});

describe('an API key', () => {
  it('is offered what the server says of it, the gateway’s operator too', () => {
    expect(holds(key(['generation:create']), 'generation:create')).toBe(true);
    expect(holds(key(['generation:create']), 'org:read')).toBe(false);
    expect(holds(hostedMaster, 'system:config')).toBe(true);
    expect(holds(hostedMaster, 'generation:create'), 'it acts in no organization').toBe(false);
  });

  it('lists the models if it generates or reads, as every person does', () => {
    expect([['generate'], ['read'], ['read', 'admin'], ['admin']].map(scopes => listsModels(key([], { scopes })))).toEqual([true, true, true, false]);
    expect(listsModels(person(org('viewer', [])))).toBe(true);
    expect(listsModels({ ...hostedMaster, scopes: ['generate', 'read', 'admin'] } as Who)).toBe(true);
  });

  it('acts on people only as the gateway’s operator', () => {
    expect(outranks(singleMaster)).toEqual(['admin', 'member', 'viewer']);
    expect(outranks(key(['org:read']))).toEqual([]);
  });
});

describe('which pages are offered', () => {
  const pages: Array<PageNeeds & { path: string }> = [
    { path: '/', needs: 'org', perm: 'org:read' }, { path: '/models', models: true }, { path: '/keys', needs: 'org', perm: ['key:read:own', 'key:read:any'] },
    { path: '/playground', needs: 'org', perm: 'generation:create' }, { path: '/audit', perm: 'audit:read' }, { path: '/spend', perm: 'org:read' }, { path: '/gateway', perm: 'system:config' },
    { path: '/members', needs: 'account' }, { path: '/users', perm: 'user:read:any', mode: 'single_tenant' },
  ];
  const offered = (who: Who, hosted: boolean | null) => pages.filter(p => missingFor(p, who, hosted) === null).map(p => p.path);

  it("a hosted gateway's master key acts in no org: only the pages that need none, or show them all", () => {
    expect(offered(hostedMaster, true)).toEqual(['/models', '/audit', '/spend', '/gateway']);
    expect(missingFor(pages.find(p => p.path === '/')!, hostedMaster, true)).toBe('org');
    expect(missingFor(pages.find(p => p.path === '/members')!, hostedMaster, true)).toBe('account');
  });

  it("a single-tenant gateway's master key acts in the deployment's org, its admin keys too, but for the accounts", () => {
    expect(offered(singleMaster, false)).toEqual(['/', '/models', '/keys', '/playground', '/audit', '/spend', '/gateway', '/users']);
    expect(offered(singleAdminKey, false)).toEqual(['/', '/models', '/keys', '/playground', '/audit', '/spend', '/gateway']);
  });

  it('a key by what it may do, whatever its organization is', () => {
    expect(offered(key(['generation:create', 'generation:read:any']), true)).toEqual(['/models', '/playground']);
    expect(offered(key(['org:read', 'generation:read:any']), true)).toEqual(['/', '/models', '/spend']);
    expect(offered(key(['org:read', 'key:read:any', 'audit:read'], { scopes: ['admin'] }), true), 'one that only manages may not list the models').toEqual(['/', '/keys', '/audit', '/spend']);
  });

  it('a person by their permissions, and the Users page only in single-tenant mode, once that is known', () => {
    const owner = person(org('owner', ['org:read', 'key:read:own', 'audit:read', 'system:config', 'user:read:any']));
    expect(offered(owner, false)).toEqual(['/', '/models', '/keys', '/audit', '/spend', '/gateway', '/members', '/users']);
    expect(offered(owner, null)).not.toContain('/users');
    expect(offered(person(org('viewer', ['org:read', 'key:read:own'])), true)).toEqual(['/', '/models', '/keys', '/spend', '/members']);
  });

  it('start on the first that says something to whoever it is', () => {
    expect(startOf(offered(person(org('viewer', ['org:read'])), true))).toBe('/');
    expect(startOf(offered(hostedMaster, true)), 'a hosted gateway’s operator').toBe('/spend');
    expect(startOf(offered(key(['generation:create']), true)), 'a key that only generates').toBe('/playground');
    expect(startOf(offered(key([]), true))).toBe('/models');
  });
});
