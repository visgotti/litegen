// Definitions are the per-vendor source configs in scripts/model-drift/providers/.
// The real-data test here is the gate that fails when someone adds a model to
// models/*.yaml without teaching the drift check how to find it upstream.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';

import { loadRegistry, loadDefinitions, validateDefinitions, formatReport } from '../lib.mjs';
import { extractQuotes, inCatalog, parseKnown, pricedRows, unwatchedPrices } from '../quotes.mjs';

const here = dirname(fileURLToPath(import.meta.url));
const REPO = join(here, '..', '..', '..');

function defsDir(files) {
  const dir = mkdtempSync(join(tmpdir(), 'drift-defs-'));
  for (const [name, src] of Object.entries(files)) writeFileSync(join(dir, name), src);
  return dir;
}

test('loadDefinitions imports every provider module in the directory, sorted by provider', async () => {
  const dir = defsDir({
    'zeta.mjs': `export default { provider: 'zeta', models: {}, sources: [{ key: 'a', url: 'https://z.test', expect: 'text', extract: /z/g }] };`,
    'acme.mjs': `export default { provider: 'acme', models: {}, sources: [{ key: 'a', url: 'https://a.test', expect: 'text', extract: /a/g }] };`,
  });
  const defs = await loadDefinitions(dir);
  assert.deepEqual(defs.map((d) => d.provider), ['acme', 'zeta']);
});

test('loadDefinitions rejects a definition whose file name and provider disagree', async () => {
  const dir = defsDir({
    'acme.mjs': `export default { provider: 'acne', models: {}, sources: [{ key: 'a', url: 'https://a.test', expect: 'text', extract: /a/g }] };`,
  });
  await assert.rejects(loadDefinitions(dir), /acme\.mjs.*acne/);
});

test('loadDefinitions rejects a definition with no sources', async () => {
  const dir = defsDir({ 'acme.mjs': `export default { provider: 'acme', models: {}, sources: [] };` });
  await assert.rejects(loadDefinitions(dir), /acme\.mjs.*sources/);
});

test('loadDefinitions rejects duplicate source keys, which would overwrite each other\'s snapshot', async () => {
  const dir = defsDir({
    'acme.mjs': `export default { provider: 'acme', models: {}, sources: [
      { key: 'a', url: 'https://a.test/1', expect: 'text', extract: /a/g },
      { key: 'a', url: 'https://a.test/2', expect: 'text', extract: /a/g },
    ] };`,
  });
  await assert.rejects(loadDefinitions(dir), /acme\.mjs.*duplicate source key "a"/);
});

test('loadDefinitions rejects a source whose fetch is not a function (url, get) => response', async () => {
  const dir = defsDir({
    'acme.mjs': `export default { provider: 'acme', models: {}, sources: [{ key: 'a', url: 'https://a.test', expect: 'text', extract: /a/g, fetch: 'yes' }] };`,
  });
  await assert.rejects(loadDefinitions(dir), /acme\.mjs.*source "a".*fetch/);
});

test('loadDefinitions rejects a source whose gone is not a function (parsed, body) => ids', async () => {
  const dir = defsDir({
    'acme.mjs': `export default { provider: 'acme', models: {}, sources: [{ key: 'a', url: 'https://a.test', expect: 'text', extract: /a/g, gone: ['x'] }] };`,
  });
  await assert.rejects(loadDefinitions(dir), /acme\.mjs.*source "a".*gone/);
});

test('loadDefinitions accepts a discover source in place of a fixed url', async () => {
  const dir = defsDir({
    'acme.mjs': `export default { provider: 'acme', models: {}, sources: [{ key: 'a', discover: { url: 'https://a.test/docs', pattern: /x/ }, expect: 'text', extract: /a/g }] };`,
  });
  assert.equal((await loadDefinitions(dir)).length, 1);
});

test('loadDefinitions rejects an unknown expect kind', async () => {
  const dir = defsDir({
    'acme.mjs': `export default { provider: 'acme', models: {}, sources: [{ key: 'a', url: 'https://a.test', expect: 'yaml', extract: /a/g }] };`,
  });
  await assert.rejects(loadDefinitions(dir), /acme\.mjs.*expect/);
});

test('loadDefinitions rejects a typings flag that is not a boolean', async () => {
  // typings: 'no' is truthy, so it would count a lineup as typings evidence.
  const dir = defsDir({
    'acme.mjs': `export default { provider: 'acme', models: {}, sources: [{ key: 'a', url: 'https://a.test', expect: 'text', extract: /a/g, typings: 'no' }] };`,
  });
  await assert.rejects(loadDefinitions(dir), /acme\.mjs.*"a".*typings/);
});

test('loadDefinitions rejects a typingsFrom that is not a map of model ids to lists of source keys', async () => {
  for (const typingsFrom of [`['schema']`, `'schema'`, `{ 'acme/x': 'schema' }`, `{ 'acme/x': [] }`, `{ 'acme/x': [1] }`]) {
    const dir = defsDir({
      'acme.mjs': `export default { provider: 'acme', models: {}, typingsFrom: ${typingsFrom}, sources: [{ key: 'a', url: 'https://a.test', expect: 'text', extract: /a/g }] };`,
    });
    await assert.rejects(loadDefinitions(dir), /acme\.mjs.*typingsFrom/, `typingsFrom: ${typingsFrom}`);
  }
});

test('loadDefinitions rejects a deprecated reader that is not a function', async () => {
  // A RegExp works for extract, so it is the likely slip here.
  const dir = defsDir({
    'acme.mjs': `export default { provider: 'acme', models: {}, sources: [{ key: 'a', url: 'https://a.test', expect: 'text', extract: /a/g, deprecated: /old-\\d/g }] };`,
  });
  await assert.rejects(loadDefinitions(dir), /acme\.mjs.*"a".*deprecated/);
});

test('loadDefinitions rejects a price note that names no model of the definition', async () => {
  const def = (extra, source = '') =>
    defsDir({ 'acme.mjs': `export default { provider: 'acme', models: { 'acme/a': 'a' }, ${extra} sources: [{ key: 'a', url: 'https://a.test', expect: 'text', extract: /a/g, ${source} }] };` });
  await assert.rejects(loadDefinitions(def('', "prices: 'all'")), /source "a" has prices/);
  await assert.rejects(loadDefinitions(def('', "prices: ['acme/b']")), /source "a" has prices[^]*acme\/b/);
  await assert.rejects(loadDefinitions(def("unpublishedPrices: { 'acme/b': 'why' },")), /unpublishedPrices[^]*acme\/b/);
  await assert.rejects(loadDefinitions(def("unpublishedPrices: { 'acme/a': '' },")), /unpublishedPrices/);
  await loadDefinitions(def("unpublishedPrices: { 'acme/a': 'billed by compute time' },", 'prices: true'));
});

test('loadDefinitions accepts a boolean typings flag and a typingsFrom map', async () => {
  const dir = defsDir({
    'acme.mjs': `export default { provider: 'acme', models: {}, typingsFrom: { 'acme/x': ['a'] }, sources: [{ key: 'a', url: 'https://a.test', expect: 'text', extract: /a/g, typings: false }] };`,
  });
  assert.equal((await loadDefinitions(dir)).length, 1);
});

test('every model in models/*.yaml is mapped by exactly one in-sync drift definition', async () => {
  const registry = loadRegistry(join(REPO, 'models'));
  const defs = await loadDefinitions(join(REPO, 'scripts', 'model-drift', 'providers'));
  assert.deepEqual(validateDefinitions(registry, defs), []);
});

// ─── formatReport ────────────────────────────────────────────────────────────

// A vendor could raise a price that no source reads and no quote holds, and the weekly run stayed clean.
test('every priced row in models/*.yaml has its price watched, or a note of why it can\'t be', async () => {
  const drift = join(here, '..');
  const modelsDir = join(REPO, 'models');
  const definitions = await loadDefinitions(join(drift, 'providers'));
  const rows = inCatalog(modelsDir, pricedRows);
  assert.ok(rows.length > 500, `only ${rows.length} priced rows were read`);
  const known = parseKnown(readFileSync(join(drift, 'quotes-known.txt'), 'utf8'));
  assert.deepEqual(unwatchedPrices({ rows, quotes: inCatalog(modelsDir, extractQuotes), known, definitions }), [],
    "quote the vendor's price beside an `@see`, or read its price page in providers/<provider>.mjs (`prices` on the source)");
  for (const d of definitions) {
    for (const s of d.sources.filter((x) => x.prices)) {
      assert.match(readFileSync(join(drift, 'snapshots', d.provider, `${s.key}.txt`), 'utf8'), /\d/, `${d.provider}/${s.key} holds no figure`);
    }
  }
});

test('formatReport names each problem with what to do about it', () => {
  const text = formatReport({
    exitCode: 2,
    providers: [
      { provider: 'acme', failed: [], new: ['gamma-3'], missing: [{ model: 'acme/beta_2', vendorIds: ['beta-2', 'beta-2-i2v'], absent: ['beta-2'] }], changed: ['docs'], sources: [{ key: 'docs', ok: true, ids: 3 }] },
      { provider: 'zeta', failed: [{ source: 'spec', error: 'HTTP 404' }], new: [], missing: [], changed: [], sources: [{ key: 'spec', ok: false, ids: 0, error: 'HTTP 404' }] },
      { provider: 'calm', failed: [], new: [], missing: [], changed: [], sources: [{ key: 'docs', ok: true, ids: 4 }] },
    ],
  });
  assert.match(text, /acme[\s\S]*new upstream[\s\S]*gamma-3/i);
  assert.match(text, /acme\/beta_2 \(not found: beta-2\)/);
  assert.match(text, /changed[\s\S]*snapshots\/acme\/docs\.txt/i);
  assert.match(text, /zeta[\s\S]*spec[\s\S]*HTTP 404/);
  assert.doesNotMatch(text, /calm.*(new|missing|FAILED)/i);
});

test('formatReport ends with the repair steps for each broken source: reproduce its url, find where it moved, fix the definition, verify twice', () => {
  const text = formatReport({
    exitCode: 2,
    providers: [
      {
        provider: 'zeta',
        failed: [{ source: 'spec', error: 'HTTP 404' }, { source: '(typings)', error: 'zeta/one: one appears in no typings snapshot' }],
        new: [], missing: [], changed: [], noBaseline: [],
        sources: [{ key: 'spec', url: 'https://zeta.test/spec.json', ok: false, ids: 0, error: 'HTTP 404' }],
      },
      { provider: 'acme', failed: [{ source: '(config)', error: 'acme/x is in models/*.yaml but not mapped' }], new: [], missing: [], changed: [], noBaseline: [], sources: [] },
      { provider: 'calm', failed: [], new: [], missing: [], changed: [], noBaseline: [], sources: [{ key: 'docs', ok: true, ids: 4 }] },
    ],
  });
  const repair = text.slice(text.indexOf('Repair'));
  assert.ok(text.indexOf('Repair') > text.indexOf('clean: calm'), 'the repair block comes after the findings');
  assert.match(repair, /zeta · spec \(HTTP 404\)/);
  assert.match(repair, /curl -sIL -m 30 'https:\/\/zeta\.test\/spec\.json'/);
  assert.match(repair, /llms\.txt/);
  assert.match(repair, /scripts\/model-drift\/providers\/zeta\.mjs/);
  assert.match(repair, /zeta · \(typings\)[^\n]*\n[^\n]*typings source/);
  assert.match(repair, /acme · \(config\)[^\n]*\n[^\n]*adapter/);
  assert.match(repair, /--provider acme,zeta --snapshots "\$D"/);
  assert.match(repair, /node --test 'scripts\/model-drift\/test\/\*\.test\.mjs'/);
  assert.doesNotMatch(repair, /calm/);
});

test('formatReport prints no repair block when no source failed', () => {
  const text = formatReport({ exitCode: 0, providers: [{ provider: 'calm', failed: [], new: [], missing: [], changed: [], noBaseline: [], sources: [{ key: 'docs', ok: true, ids: 4 }] }] });
  assert.doesNotMatch(text, /Repair/);
});

test('formatReport lists a source with no baseline, so its first snapshot gets a whole-file review', () => {
  const text = formatReport({
    exitCode: 1,
    providers: [
      { provider: 'meshy', failed: [], new: [], missing: [], changed: [], noBaseline: ['openapi'], sources: [{ key: 'openapi', ok: true, ids: 3 }] },
      { provider: 'calm', failed: [], new: [], missing: [], changed: [], noBaseline: [], sources: [{ key: 'docs', ok: true, ids: 4 }] },
    ],
  });
  assert.match(text, /meshy\n[\s\S]*no baseline[\s\S]*openapi/);
  assert.match(text, /clean: calm\n/);
});

test('formatReport lists a carried model the vendor deprecated that models/*.yaml does not record', () => {
  const text = formatReport({
    exitCode: 1,
    providers: [
      { provider: 'fal', failed: [], new: [], missing: [], changed: [], noBaseline: [], deprecated: [{ model: 'fal/auraflow', vendorIds: ['fal-ai/aura-flow'] }], sources: [{ key: 'carried-image', ok: true, ids: 7 }] },
      { provider: 'calm', failed: [], new: [], missing: [], changed: [], noBaseline: [], deprecated: [], sources: [{ key: 'docs', ok: true, ids: 4 }] },
    ],
  });
  assert.match(text, /fal\n[\s\S]*deprecated upstream: fal\/auraflow \(fal-ai\/aura-flow\)/);
  assert.match(text, /clean: calm\n/);
});
