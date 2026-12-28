import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import { MAY } from './roles';

// What a role may do is told once, in the table of docs/accounts.md: the pages say it in the same words.

describe('what each role may do', () => {
  it('is what the documents say', () => {
    const accounts = readFileSync(new URL('../../../docs/accounts.md', import.meta.url), 'utf8').replaceAll("'", '’');
    const table = [...accounts.matchAll(/^\| \*\*(\w+)\*\* \| (.+?) \|$/gm)].map(([, role, may]) => [role.toLowerCase(), may.replace(/\[([^\]]+)\]\([^)]*\)/g, '$1')]);
    expect(table.map(([role]) => role)).toEqual(['owner', 'admin', 'member', 'viewer']);
    expect(MAY).toEqual(Object.fromEntries(table));
  });
});
