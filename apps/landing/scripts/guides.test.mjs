/** The guides the site links to are pages of this repository, each with a name in every language. */
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { existsSync, readFileSync } from 'node:fs';
import { GUIDES } from '../src/config/guides.ts';

const read = (path) => readFileSync(new URL(`../${path}`, import.meta.url), 'utf8');

test('every guide the site names is in the repository', () => {
  assert.ok(GUIDES.length >= 10);
  assert.deepEqual(GUIDES.filter(({ file }) => !existsSync(new URL(`../../../${file}`, import.meta.url))), []);
  assert.equal(new Set(GUIDES.map((g) => g.file)).size, GUIDES.length);
  for (const locale of ['en', 'es']) assert.deepEqual(Object.keys(JSON.parse(read(`messages/${locale}.json`)).guides.items), GUIDES.map((g) => g.key), locale);
});

test('so is every guide a text of the site names', () => {
  for (const locale of ['en', 'es']) {
    const named = read(`messages/${locale}.json`).match(/docs\/[\w/-]+\.md/g) ?? [];
    assert.deepEqual(named.filter((file) => !existsSync(new URL(`../../../${file}`, import.meta.url))), [], locale);
  }
});
